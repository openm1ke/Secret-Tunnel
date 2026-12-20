import SwiftUI

/// The same 400 × 164 artboard as Android. Only light and traffic need a clock.
struct TunnelLandscape: View {
    enum Phase { case off, waiting, on }
    let phase: Phase
    let sample: TrafficSample?
    let unobstructed: Bool

    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled

    // These are Android's shared PNG resources, bundled outside Assets.xcassets.
    static let day = load("tunnel_day")
    static let night = load("tunnel_night")
    static let light = load("tunnel_light")

    private static func load(_ name: String) -> UIImage {
        guard let url = Bundle.main.url(forResource: name, withExtension: "png"),
              let image = UIImage(contentsOfFile: url.path) else {
            assertionFailure("Missing tunnel scene resource \(name)")
            return UIImage()
        }
        return image
    }

    var body: some View {
        Image(uiImage: scheme == .dark ? Self.night : Self.day)
            .resizable()
            .aspectRatio(400.0 / 164.0, contentMode: .fit)
            .overlay {
                GeometryReader { frame in
                    let visible = frame.frame(in: .named("tunnelViewport")).maxY > 0
                    let motion = visible && unobstructed && scenePhase == .active && !reduceMotion && !lowPower
                    let fresh = phase == .on && sample?.isFresh == true
                    let down = fresh && (sample?.down ?? 0) > 0
                    let up = fresh && (sample?.up ?? 0) > 0
                    let moving = motion && (phase == .waiting || down || up)
                    TimelineView(.animation(minimumInterval: 1 / 30, paused: !moving)) { tick in
                        let time = tick.date.timeIntervalSinceReferenceDate
                        let pulse = motion ? 0.55 + 0.29 * sin(time * .pi / 0.9) : 0.55
                        ZStack {
                            Image(uiImage: Self.light)
                                .resizable()
                                .opacity(phase == .on ? 1 : phase == .waiting ? pulse : 0)
                                .animation(motion ? .easeOut(duration: 0.36) : nil, value: phase)
                            if motion && (down || up) {
                                Canvas { context, size in
                                    context.scaleBy(x: size.width / 400, y: size.height / 164)
                                    let t = time.truncatingRemainder(dividingBy: 1.4) / 1.4
                                    if down {
                                        lane(&context, side: -1, phase: t, color: Color(red: 0.54, green: 0.87, blue: 1))
                                    }
                                    if up {
                                        let u = (t + 0.36).truncatingRemainder(dividingBy: 1)
                                        lane(&context, side: 1, phase: 1 - u, color: Color(red: 1, green: 0.74, blue: 0.37))
                                    }
                                }
                            }
                        }
                    }
                }
            }
            .clipped()
            .accessibilityHidden(true)
            .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange)) { _ in
                lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
            }
    }

    private func lane(_ context: inout GraphicsContext, side: Double, phase: Double, color: Color) {
        let start = phase * phase
        let end = start + 0.12 + start * 0.15
        func point(_ p: Double) -> CGPoint {
            CGPoint(x: 200 + side * (5 + p * 109), y: 116 + 48 * p)
        }
        let streak = Path { path in
            path.move(to: point(start))
            path.addLine(to: point(end))
        }
        let alpha = sin(.pi * phase)
        let width = 1.5 + start * 2
        for (ink, thickness) in [(color.opacity(0.25), 2.8), (color, 1.0), (Color.white, 0.44)] {
            context.stroke(streak, with: .color(ink.opacity(alpha)), style: StrokeStyle(lineWidth: width * thickness, lineCap: .round))
        }
    }
}
