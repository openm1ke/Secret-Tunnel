import Foundation

/// One instance per launch. Only the native packet reader may signal readiness.
final class HevEngine {
    private let lock = NSLock()
    private let started = DispatchSemaphore(value: 0)
    private let finished = DispatchGroup()
    private var ready = false
    private var exited = false
    private var stopping = false

    var running: Bool {
        lock.lock(); defer { lock.unlock() }
        return ready && !exited && !stopping
    }

    private func readerReady() {
        lock.lock()
        ready = true
        lock.unlock()
        started.signal()
    }

    func start(fd: Int32, config: String, timeout: DispatchTimeInterval = .seconds(3),
               onExit: @escaping (Int32) -> Void) throws {
        finished.enter()
        let thread = Thread { [self] in
            st_hev_on_ready({ context in
                guard let context else { return }
                Unmanaged<HevEngine>.fromOpaque(context).takeUnretainedValue().readerReady()
            }, Unmanaged.passUnretained(self).toOpaque())
            let code = Array(config.utf8).withUnsafeBufferPointer {
                hev_socks5_tunnel_main_from_str($0.baseAddress, UInt32($0.count), fd)
            }
            st_hev_on_ready(nil, nil)
            lock.lock()
            exited = true
            let notify = ready && !stopping
            lock.unlock()
            started.signal()
            finished.leave()
            if notify { onExit(code) }
        }
        thread.name = "hev-socks5-tunnel"
        thread.stackSize = 1 << 20
        thread.start()
        guard started.wait(timeout: .now() + timeout) == .success, running else {
            _ = stop()
            throw NSError(domain: "SecretTunnel", code: 2, userInfo: [
                NSLocalizedDescriptionKey: "Обработчик пакетов не подтвердил готовность."
            ])
        }
    }

    func stop() -> Bool {
        lock.lock()
        let quit = !exited && !stopping
        stopping = true
        lock.unlock()
        if quit { hev_socks5_tunnel_quit() }
        return finished.wait(timeout: .now() + .seconds(3)) == .success
    }
}
