package dev.secrettunnel.probe;

import android.app.Activity;
import android.content.Context;
import android.net.ConnectivityManager;
import android.net.InetAddresses;
import android.net.NetworkCapabilities;
import java.net.*;
import java.util.Arrays;
import org.json.JSONObject;

/** One authorized lab endpoint. No DNS resolution or public fallback. */
final class ProtectionProbe {
    static void run(Activity activity) {
        run(activity, activity.getIntent(), () -> activity.runOnUiThread(activity::finish));
    }
    static void run(Context activity, android.content.Intent intent, Runnable finish) {
        JSONObject out = new JSONObject();
        try {
            String host;
            try (java.io.BufferedReader file = new java.io.BufferedReader(new java.io.InputStreamReader(
                    activity.openFileInput("lab-address"), java.nio.charset.StandardCharsets.US_ASCII))) {
                host = file.readLine();
            }
            InetAddress address = InetAddresses.parseNumericAddress(host);
            String token = intent.getStringExtra("lab_token");
            if ((!address.isSiteLocalAddress() && !intent.getBooleanExtra("lab_public_fixture", false))
                    || address.isAnyLocalAddress() || address.isMulticastAddress()
                    || !token.matches("[a-f0-9]{24}")) return;
            byte[] data = token.getBytes(java.nio.charset.StandardCharsets.US_ASCII);
            ConnectivityManager cm = activity.getSystemService(ConnectivityManager.class);
            NetworkCapabilities caps = cm.getNetworkCapabilities(cm.getActiveNetwork());
            out.put("vpn", caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN));
            out.put("token", token);
            InetSocketAddress dest = new InetSocketAddress(address, 32010);
            try (Socket tcp = new Socket()) {
                tcp.connect(dest, 1300);
                tcp.setSoTimeout(1300);
                tcp.getOutputStream().write(data);
                byte[] echo = new byte[data.length];
                new java.io.DataInputStream(tcp.getInputStream()).readFully(echo);
                out.put("tcp", Arrays.equals(echo, data));
            } catch (java.io.IOException e) { out.put("tcp", false); }
            try (DatagramSocket udp = new DatagramSocket()) {
                udp.connect(dest);
                udp.setSoTimeout(1300);
                udp.send(new DatagramPacket(data, data.length));
                DatagramPacket response = new DatagramPacket(new byte[64], 64);
                udp.receive(response);
                out.put("udp", response.getLength()==data.length && Arrays.equals(data, Arrays.copyOf(response.getData(),data.length)));
            } catch (java.io.IOException e) { out.put("udp", false); }
            try (java.io.OutputStream file = activity.openFileOutput("protection.json", Context.MODE_PRIVATE)) {
                file.write(out.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            }
        } catch (Exception ignored) {
            // The host rejects missing results and stale tokens.
        } finally { finish.run(); }
    }
}
