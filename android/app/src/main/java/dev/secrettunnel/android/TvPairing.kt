package dev.secrettunnel.android

import java.io.DataInputStream
import java.io.DataOutputStream
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

// One visible TV screen, one short-lived local receiver. The QR secret never
// travels over the socket. Authenticate the TV before sending even ciphertext.
internal class TvPairing private constructor(
    private val address: InetAddress, private val port: Int, private val key: ByteArray
) {
    companion object {
        private const val PREFIX = "STTV1"
        private val rng = SecureRandom()
        private fun random(n: Int) = ByteArray(n).also(rng::nextBytes)
        private fun local(address: InetAddress): Boolean =
            address is Inet4Address && address.isSiteLocalAddress

        fun localAddress(): InetAddress = NetworkInterface.getNetworkInterfaces().toList()
            .filter { it.isUp && !it.isLoopback && (it.name.startsWith("wlan") || it.name.startsWith("eth")) }
            .flatMap { it.inetAddresses.toList() }.first { local(it) }

        fun scan(text: String): TvPairing {
            require(text.length <= 96)
            val parts = text.split('|')
            require(parts.size == 4 && parts[0] == PREFIX)
            val bytes = parts[1].split('.').map { it.toUByte().toByte() }
            require(bytes.size == 4)
            val ip = InetAddress.getByAddress(bytes.toByteArray())
            val port = parts[2].toInt()
            val key = Base64.getUrlDecoder().decode(parts[3])
            require(local(ip) && port in 1024..65535 && key.size == 32)
            return TvPairing(ip,port,key)
        }

        fun receive(server: ServerSocket, display: (String) -> Unit): Pair<String,String> {
            require(local(server.inetAddress))
            val tv = TvPairing(server.inetAddress,server.localPort,random(32))
            val end = System.nanoTime() + 120_000_000_000L
            val accepted = java.util.concurrent.atomic.AtomicReference<Socket>()
            val watchdog = java.util.Timer(true)
            watchdog.schedule(object: java.util.TimerTask() {
                override fun run() { server.close(); accepted.get()?.close() }
            },120000L)
            try {
                display("$PREFIX|${tv.address.hostAddress}|${tv.port}|" +
                    Base64.getUrlEncoder().withoutPadding().encodeToString(tv.key))
                while (!server.isClosed && System.nanoTime() < end) {
                    server.accept().use { socket ->
                        accepted.set(socket)
                        if (server.isClosed || !local(socket.inetAddress)) return@use
                        val deadline = System.nanoTime() + 5_000_000_000L
                        socket.soTimeout = 3000
                        val input = DataInputStream(socket.getInputStream())
                        val output = DataOutputStream(socket.getOutputStream())
                        try {
                            val challenge = ByteArray(32).also(input::readFully)
                            val nonce = random(32)
                            tv.write(output,1,challenge,nonce)
                            val packet = tv.read(input,2,challenge+nonce)
                            require(System.nanoTime() < deadline)
                            val parts = packet.decodeToString().split('\n')
                            require(parts.size == 2 && parts[0].startsWith("secrettunnel://pair#stp1.") && parts[1].length in 20..32)
                            require(!server.isClosed && System.nanoTime() < end)
                            tv.write(output,3,challenge+nonce,byteArrayOf(1))
                            return parts[0] to parts[1]
                        } catch (_: java.io.IOException) {
                            // A stray LAN connection must not consume the invitation.
                        } catch (_: java.security.GeneralSecurityException) {
                        } catch (_: IllegalArgumentException) {
                        }
                    }
                }
                throw SocketTimeoutException()
            } finally {
                watchdog.cancel()
                tv.key.fill(0)
                server.close()
            }
        }
    }

    private fun cipher(mode: Int, iv: ByteArray, kind: Int, context: ByteArray) =
        Cipher.getInstance("AES/GCM/NoPadding").apply {
            init(mode,SecretKeySpec(key,"AES"),GCMParameterSpec(128,iv))
            updateAAD(PREFIX.toByteArray() + kind.toByte() + context)
        }

    private fun write(out: DataOutputStream, kind:Int, context:ByteArray, value:ByteArray) {
        val iv=random(12)
        val frame=cipher(Cipher.ENCRYPT_MODE,iv,kind,context).doFinal(value)
        require(frame.size <= 20000)
        out.writeInt(frame.size)
        out.write(iv)
        out.write(frame)
        out.flush()
    }

    private fun read(input:DataInputStream, kind:Int, context:ByteArray):ByteArray {
        val length=input.readInt()
        require(length in 16..20000)
        val iv=ByteArray(12).also(input::readFully)
        return cipher(Cipher.DECRYPT_MODE,iv,kind,context).doFinal(ByteArray(length).also(input::readFully))
    }

    fun send(link:String, code:String) {
        require(link.startsWith("secrettunnel://pair#stp1."))
        try {
            Socket().use { socket ->
                socket.connect(InetSocketAddress(address,port),3500)
                socket.soTimeout=4000
                val input=DataInputStream(socket.getInputStream())
                val output=DataOutputStream(socket.getOutputStream())
                val challenge=random(32)
                output.write(challenge)
                val nonce=read(input,1,challenge)
                require(nonce.size==32)
                write(output,2,challenge+nonce,"$link\n$code".toByteArray())
                require(read(input,3,challenge+nonce).contentEquals(byteArrayOf(1)))
            }
        } finally { key.fill(0) }
    }
}
