package dev.secrettunnel.probe;

import android.app.Activity;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.os.Bundle;
import android.widget.TextView;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import org.json.JSONObject;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.*;

/** Separate UID: ordinary Android sockets by default, explicit SOCKS mode only for DNS fixtures. */
public class ProbeActivity extends Activity {
    private static byte[] dnsQuery(int id) {
        byte[] query = {0,0,1,0,0,1,0,0,0,0,0,0,7,'e','x','a','m','p','l','e',3,'c','o','m',0,0,1,0,1};
        query[0]=(byte)(id>>8); query[1]=(byte)id; return query;
    }
    private static void stress(JSONObject result,int count) throws Exception {
        ExecutorService pool=Executors.newFixedThreadPool(24);
        List<DatagramSocket> sockets=new ArrayList<>();
        try {
            List<Callable<Boolean>> queries=new ArrayList<>();
            for(int i=0;i<count;i++) {
                DatagramSocket socket=new DatagramSocket(); socket.setSoTimeout(12000); sockets.add(socket);
                final int id=1000+i;
                queries.add(()->{
                    byte[] query=dnsQuery(id);
                    socket.send(new DatagramPacket(query,query.length,InetAddress.getByName("1.1.1.1"),53));
                    DatagramPacket response=new DatagramPacket(new byte[4096],4096); socket.receive(response);
                    byte[] data=response.getData();
                    return response.getLength()>=12&&data[0]==query[0]&&data[1]==query[1]&&(data[2]&128)!=0&&(data[3]&15)==0;
                });
            }
            int replies=0;
            for(Future<Boolean> future:pool.invokeAll(queries,20,TimeUnit.SECONDS)) {
                try {if(future.get())replies++;} catch(Exception ignored) { }
            }
            result.put("udp_parallel_replies",replies);
            result.put("udp_parallel_expected",count);
            // Keep all UDP sockets open while HTTPS runs, as a media app would.
            List<Callable<Long>> downloads=new ArrayList<>();
            for(int i=0;i<4;i++) downloads.add(()->{
                HttpURLConnection connection=(HttpURLConnection)new URL("https://speed.cloudflare.com/__down?bytes=2097152").openConnection();
                connection.setConnectTimeout(15000);connection.setReadTimeout(30000);
                try {
                    if(connection.getResponseCode()!=200)throw new java.io.IOException("Download HTTP status");
                    long downloaded=0;byte[] buffer=new byte[32768];
                    try(java.io.InputStream input=connection.getInputStream()) {
                        int length;while((length=input.read(buffer))>=0){downloaded+=length;if(downloaded>2097152)throw new java.io.IOException("Download too large");}
                    }
                    if(downloaded!=2097152)throw new java.io.IOException("Incomplete download: "+downloaded);
                    return downloaded;
                } finally {connection.disconnect();}
            });
            int complete=0;long bytes=0;
            for(Future<Long> future:pool.invokeAll(downloads,45,TimeUnit.SECONDS)) {
                try {bytes+=future.get();complete++;} catch(Exception ignored) { }
            }
            result.put("https_parallel_complete",complete);result.put("https_parallel_bytes",bytes);
            result.put("stress_passed",replies==count&&complete==4);
        } finally {for(DatagramSocket socket:sockets)socket.close();pool.shutdownNow();}
    }
    private static byte[] read(java.io.InputStream input) throws java.io.IOException {
        try (java.io.InputStream stream = input; java.io.ByteArrayOutputStream output = new java.io.ByteArrayOutputStream()) {
            byte[] buffer = new byte[8192]; int length;
            while ((length = stream.read(buffer)) >= 0) {
                if (output.size() + length > 1024 * 1024) throw new java.io.IOException("Response too large");
                output.write(buffer, 0, length);
            }
            return output.toByteArray();
        }
    }
    // The phone may have no native IPv6. Check the observed exit separately
    // from the local default route and the lab-only echo fixture.
    private void ipv6Exit(TextView output) {
        JSONObject result = new JSONObject();
        try {
            ConnectivityManager manager = getSystemService(ConnectivityManager.class);
            NetworkCapabilities caps = manager.getNetworkCapabilities(manager.getActiveNetwork());
            boolean vpn = caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN);
            result.put("vpn", vpn);
            if (!vpn) throw new IllegalStateException("VPN required");
            HttpURLConnection ip = (HttpURLConnection) new URL("https://api6.ipify.org/").openConnection();
            ip.setConnectTimeout(12000);
            ip.setReadTimeout(12000);
            ip.setUseCaches(false);
            ip.setInstanceFollowRedirects(false);
            try {
                int status = ip.getResponseCode();
                result.put("https_status", status);
                if (status != 200) throw new java.io.IOException("Unexpected HTTP status");
                String value = new String(read(ip.getInputStream()), StandardCharsets.US_ASCII).trim();
                if (!value.contains(":") || !value.matches("[0-9A-Fa-f:]+")
                        || !(InetAddress.getByName(value) instanceof Inet6Address))
                    throw new java.io.IOException("Expected an IPv6 literal");
                result.put("egress_ip", value);
            } finally { ip.disconnect(); }
        } catch (Exception error) {
            try { result.put("error", error.getClass().getSimpleName()); } catch (Exception ignored) { }
        }
        try (java.io.FileOutputStream file = openFileOutput("ipv6-exit.json", MODE_PRIVATE)) {
            file.write(result.toString().getBytes(StandardCharsets.UTF_8));
        } catch (java.io.IOException error) {
            runOnUiThread(() -> output.setText("Failed to save IPv6 probe"));
            return;
        }
        runOnUiThread(() -> output.setText(result.has("egress_ip")
            ? "IPv6 observed. Verify exit address." : "IPv6 probe failed"));
    }

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        if (getIntent().getBooleanExtra("continuous_leak_fixture", false)) {
            startForegroundService(new android.content.Intent(this, ContinuousProbeService.class));
            finish();
            return;
        }
        if (getIntent().hasExtra("lab_token")) {
            if (android.os.Build.VERSION.SDK_INT >= 29) new Thread(() -> ProtectionProbe.run(this)).start();
            else finish();
            return;
        }
        TextView output = new TextView(this); output.setPadding(24, 48, 24, 24);
        output.setText("Checking raw TCP, UDP and DNS…"); setContentView(output);
        if (getIntent().getBooleanExtra("socks_domain_fixture", false)) {
            new Thread(() -> SocksDomainProbe.run(this, output), "socks-domain-probe").start();
            return;
        }
        if (getIntent().getBooleanExtra("dns_policy_fixture", false)) {
            new Thread(() -> DnsPolicyProbe.run(this, output), "dns-policy-probe").start();
            return;
        }
        if (getIntent().getBooleanExtra("ipv6_exit", false)) {
            new Thread(() -> ipv6Exit(output), "ipv6-exit-probe").start();
            return;
        }
        if (getIntent().getBooleanExtra("ipv6_fixture", false)) {
            new Thread(() -> Ipv6Probe.run(this, output), "ipv6-fixture-probe").start();
            return;
        }
        if (getIntent().hasExtra("soak_seconds")) {
            new Thread(() -> LongSessionProbe.run(this, output), "long-session-probe").start();
            return;
        }
        new Thread(() -> {
            JSONObject result = new JSONObject();
            try {
                result.put("package", getPackageName());
                ConnectivityManager manager = getSystemService(ConnectivityManager.class);
                NetworkCapabilities caps = manager.getNetworkCapabilities(manager.getActiveNetwork());
                result.put("vpn", caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN));
                result.put("metered",manager.isActiveNetworkMetered());
                android.net.LinkProperties links=manager.getLinkProperties(manager.getActiveNetwork());
                result.put("ipv6_route",links!=null&&links.getRoutes().stream().anyMatch(route->route.isDefaultRoute()&&route.getDestination().getAddress() instanceof Inet6Address));
                result.put("dns", InetAddress.getAllByName("example.com").length > 0);
                HttpURLConnection https = (HttpURLConnection)new URL("https://example.com/").openConnection();
                https.setConnectTimeout(12000); https.setReadTimeout(12000);
                try { result.put("https_status", https.getResponseCode());
                    result.put("https_bytes", read(https.getInputStream()).length);
                } finally { https.disconnect(); }
                HttpURLConnection ip = (HttpURLConnection)new URL("https://api.ipify.org/").openConnection();
                ip.setConnectTimeout(12000); ip.setReadTimeout(12000);
                try { result.put("egress_ip", new String(read(ip.getInputStream()), StandardCharsets.UTF_8).trim()); }
                finally { ip.disconnect(); }
                int replies = 0;
                try (DatagramSocket udp = new DatagramSocket()) {
                    udp.setSoTimeout(8000);
                    byte[] query = {0,0,1,0,0,1,0,0,0,0,0,0,7,'e','x','a','m','p','l','e',3,'c','o','m',0,0,1,0,1};
                    for (int i = 0; i < 8; i++) {
                        int id = new SecureRandom().nextInt(65536);
                        query[0] = (byte)(id >> 8); query[1] = (byte)id;
                        udp.send(new DatagramPacket(query, query.length, InetAddress.getByName("1.1.1.1"), 53));
                        DatagramPacket response = new DatagramPacket(new byte[4096], 4096); udp.receive(response);
                        byte[] data = response.getData();
                        if (response.getLength() < 12 || data[0] != query[0] || data[1] != query[1] || (data[2] & 128) == 0 || (data[3] & 15) != 0)
                            throw new IllegalStateException("Invalid UDP DNS response");
                        replies++;
                    }
                }
                result.put("udp_dns_replies", replies);
                result.put("passed", result.getBoolean("dns") && result.getInt("https_status") == 200 && replies == 8);
                if(getIntent().getBooleanExtra("stress",false)) {
                    stress(result,Math.max(1,Math.min(1024,getIntent().getIntExtra("udp_count",24))));
                    result.put("passed",result.getBoolean("passed")&&result.optBoolean("stress_passed"));
                }
                if (getIntent().getBooleanExtra("after_idle", false)) {
                    if (!result.getBoolean("vpn")) throw new IllegalStateException("VPN required");
                    NetworkBenchmark.afterIdle(result, false);
                    if (result.getBoolean("passed") && getIntent().getBooleanExtra("paired_fixture", false)) {
                        Thread.sleep(2000);
                        JSONObject fixed = new JSONObject().put("passed", true);
                        result.put("fixed", fixed);
                        NetworkBenchmark.afterIdle(fixed, true);
                        if (!fixed.getBoolean("passed")) result.put("passed", false);
                    }
                } else if (getIntent().getBooleanExtra("benchmark", false)) NetworkBenchmark.run(result);
            } catch (Exception error) {
                try { result.put("passed", false); result.put("error", error.toString()); } catch (Exception ignored) { }
            }
            try (java.io.FileOutputStream file = openFileOutput("result.json", MODE_PRIVATE)) {
                file.write(result.toString(2).getBytes(StandardCharsets.UTF_8));
            } catch (Exception ignored) { }
            runOnUiThread(() -> output.setText(result.optBoolean("passed") ?
                "PASS\nVPN: " + result.optBoolean("vpn") + "\nHTTPS 200\nDNS OK\nUDP DNS: 8/8\n" +
                (result.has("stress_passed")?"UDP parallel: "+result.optInt("udp_parallel_replies")+"/"+result.optInt("udp_parallel_expected")+"\nHTTPS downloads: "+result.optInt("https_parallel_complete")+"/4, "+result.optLong("https_parallel_bytes")+" bytes\n":"")+getPackageName() :
                "FAIL\n" + result.optString("error")));
        }, "raw-network-probe").start();
    }
}
