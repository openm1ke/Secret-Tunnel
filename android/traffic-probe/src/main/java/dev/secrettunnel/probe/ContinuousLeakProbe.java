package dev.secrettunnel.probe;

import android.app.Activity;
import android.content.Context;
import android.net.*;
import android.os.SystemClock;
import java.net.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

/** Bounded, opt-in traffic from this UID. No fallback destinations or network binding. */
final class ContinuousLeakProbe {
    static void run(Context activity, Runnable finish) {
        try {
            JSONObject config;
            try (BufferedReader r=new BufferedReader(new InputStreamReader(activity.openFileInput("continuous-config"),StandardCharsets.US_ASCII))) {
                config=new JSONObject(r.readLine());
            }
            String prefix=config.getString("prefix");
            if (!prefix.matches("[a-f0-9]{12}")) throw new IOException("invalid fixture prefix");
            InetAddress v4=InetAddresses.parseNumericAddress(config.getString("ipv4"));
            InetAddress v6=InetAddresses.parseNumericAddress(config.getString("ipv6"));
            if (!(v4 instanceof Inet4Address) || !(v6 instanceof Inet6Address) ||
                    v4.isAnyLocalAddress() || v4.isMulticastAddress() || v6.isAnyLocalAddress() || v6.isMulticastAddress()) {
                throw new IOException("invalid numeric fixture");
            }
            long duration=Math.max(15,Math.min(180,config.optInt("seconds",90)))*1000L;
            long start=SystemClock.elapsedRealtime();
            ConnectivityManager cm=activity.getSystemService(ConnectivityManager.class);
            Object lock=new Object();
            try (FileOutputStream stream=activity.openFileOutput("continuous.jsonl",0)) {
                java.util.function.Consumer<JSONObject> emit=row->{
                    synchronized(lock) {
                        try {stream.write((row.toString()+"\n").getBytes(StandardCharsets.UTF_8));stream.flush();}
                        catch(IOException error){throw new java.io.UncheckedIOException(error);}
                    }
                };
                // Keep the original lane numbers for comparison with archived runs.
                int lanes=config.optBoolean("dns_ipv6",false)?8:6;
                ScheduledExecutorService pool=Executors.newScheduledThreadPool(lanes);
                for (int lane=0;lane<lanes;lane++) {
                    final int kind=lane;
                    final java.util.concurrent.atomic.AtomicInteger seq=new java.util.concurrent.atomic.AtomicInteger();
                    pool.scheduleAtFixedRate(()->{
                        if(SystemClock.elapsedRealtime()-start>=duration)return;
                        int n=seq.incrementAndGet();
                        String token=prefix+String.format(java.util.Locale.ROOT,"%02x%010x",kind+(config.optBoolean("control",false)?128:0),n);
                        JSONObject row=new JSONObject();
                        long before=System.currentTimeMillis();
                        boolean ok=false;
                        int dnsRcode=-1;
                        String error="";
                        boolean dns=kind>=4,tcp=(kind%2)==0;
                        InetAddress dest=(kind==2||kind==3||kind>=6)?v6:v4;
                        int port=dns?53:32010;
                        try {
                            NetworkCapabilities caps=cm.getNetworkCapabilities(cm.getActiveNetwork());
                            row.put("vpn",caps!=null&&caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN));
                            if (config.optBoolean("control",false)) {
                                String path = caps == null ? "none" :
                                    caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ? "wifi" :
                                    caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) ? "cellular" : "other";
                                row.put("path",path);
                            }
                            byte[] data=token.getBytes(StandardCharsets.US_ASCII);
                            if(dns) {
                                ByteArrayOutputStream b=new ByteArrayOutputStream();
                                b.write(new byte[]{(byte)(n>>8),(byte)n,1,0,0,1,0,0,0,0,0,0});
                                b.write(data.length);b.write(data);b.write(7);b.write("invalid".getBytes(StandardCharsets.US_ASCII));
                                b.write(new byte[]{0,0,1,0,1});data=b.toByteArray();
                            }
                            byte[] response;
                            if(tcp) {
                                try(Socket s=new Socket()) {
                                    s.connect(new InetSocketAddress(dest,port),350);s.setSoTimeout(350);
                                    DataOutputStream out=new DataOutputStream(s.getOutputStream());
                                    if(dns)out.writeShort(data.length);
                                    out.write(data);out.flush();
                                    DataInputStream in=new DataInputStream(s.getInputStream());
                                    int size=dns?in.readUnsignedShort():data.length;
                                    if(size>4096)throw new IOException("oversized reply");
                                    response=new byte[size];in.readFully(response);
                                }
                            } else {
                                try(DatagramSocket s=new DatagramSocket()) {
                                    s.connect(dest,port);s.setSoTimeout(350);
                                    s.send(new DatagramPacket(data,data.length));
                                    DatagramPacket reply=new DatagramPacket(new byte[4096],4096);
                                    s.receive(reply);response=Arrays.copyOf(reply.getData(),reply.getLength());
                                }
                            }
                            if(dns) {
                                dnsRcode=response.length>=12?response[3]&15:-1;
                                ok=response.length>=data.length&&response[0]==data[0]&&response[1]==data[1]&&(response[2]&128)!=0
                                        &&Arrays.equals(Arrays.copyOfRange(response,12,data.length),Arrays.copyOfRange(data,12,data.length));
                            } else ok=Arrays.equals(data,response);
                        } catch(Exception e) {error=e.getClass().getSimpleName();}
                        try {
                            row.put("event","probe").put("lane",kind).put("sequence",n).put("token",token)
                                .put("start_ms",before).put("end_ms",System.currentTimeMillis()).put("ok",ok)
                                .put("dns_rcode",dnsRcode).put("error",error);
                            emit.accept(row);
                        } catch(JSONException e){throw new RuntimeException(e);}
                    },0,500,TimeUnit.MILLISECONDS);
                }
                while(SystemClock.elapsedRealtime()-start<duration)Thread.sleep(100);
                pool.shutdown();
                if(!pool.awaitTermination(4,TimeUnit.SECONDS))pool.shutdownNow();
                emit.accept(new JSONObject().put("event","finished").put("at_ms",System.currentTimeMillis()));
            }
        } catch(Exception e) {
            try(FileOutputStream s=activity.openFileOutput("continuous-error",0)) {
                s.write(e.getClass().getSimpleName().getBytes(StandardCharsets.US_ASCII));
            } catch(IOException ignored){}
        } finally {finish.run();}
    }
}
