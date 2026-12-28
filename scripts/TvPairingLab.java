// Run with the compiled Android TvPairing classes and Kotlin stdlib.
// ANDROID_SERIAL selects an isolated QA install. No camera, no owner credentials.
import dev.secrettunnel.android.TvPairing;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.ServerSocket;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;
import kotlin.Unit;

class TvPairingLab {
    private static final String PKG = "dev.secrettunnel.android.protectionlab";

    public static void main(String[] args) throws Exception {
        if (args.length != 1 || System.getenv("ANDROID_SERIAL") == null)
            throw new IllegalArgumentException("Select ANDROID_SERIAL and supply the computer's LAN IPv4");
        var address = InetAddress.getByName(args[0]);
        if (!address.isSiteLocalAddress() || NetworkInterface.getByInetAddress(address) == null)
            throw new IllegalArgumentException("Local private IPv4 required");
        try (var listener = new ServerSocket(0, 2, address)) {
            var result = TvPairing.Companion.receive(listener, token -> {
                try {
                    // Keep the single-use token out of command lines and transcripts.
                    var push = new ProcessBuilder("adb", "shell", "-T",
                        "run-as " + PKG + " sh -c 'umask 077; cat >cache/test-tv-request'").start();
                    try (var input = push.getOutputStream()) {
                        input.write(token.getBytes(StandardCharsets.US_ASCII));
                    }
                    if (!push.waitFor(5, TimeUnit.SECONDS) || push.exitValue() != 0)
                        throw new IllegalStateException("QA fixture unavailable");
                    new ProcessBuilder("adb", "shell", "am", "instrument", "-w",
                        "-e", "class", "dev.secrettunnel.android.TvSenderTest", "-e", "tvSender", "true",
                        PKG + ".test/androidx.test.runner.AndroidJUnitRunner").inheritIO().start();
                    return Unit.INSTANCE;
                } catch (Exception e) {
                    throw new IllegalStateException(e);
                }
            });
            if (!"secrettunnel://pair#stp1.test-only".equals(result.getFirst()) ||
                !"0000-0000-0000-0000-0000".equals(result.getSecond()) || !listener.isClosed())
                throw new AssertionError("Invalid fixture or open port");
            System.out.println("PASS: TV transport and listener shutdown");
        } finally {
            new ProcessBuilder("adb", "shell", "run-as", PKG, "rm", "-f",
                "cache/test-tv-request").start().waitFor(5, TimeUnit.SECONDS);
        }
    }
}
