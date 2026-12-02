package dev.secrettunnel.probe;

import android.app.Activity;
import android.net.*;
import android.widget.TextView;
import java.net.*;
import java.io.*;
import java.util.*;
import org.json.*;

/** Ordinary selected-UID sockets, without SOCKS or access to the tunnel app. */
final class DnsPolicyProbe {
    static byte[] query(int id) {
        byte[] q={0,0,1,0,0,1,0,0,0,0,0,0,7,'e','x','a','m','p','l','e',3,'c','o','m',0,0,1,0,1};
        q[0]=(byte)(id>>8);q[1]=(byte)id;return q;
    }
    static void validate(byte[] q,byte[] reply) throws IOException {
        if(reply.length<q.length || reply[0]!=q[0] || reply[1]!=q[1] || (reply[2]&128)==0 || (reply[3]&15)!=0)
            throw new IOException("Invalid DNS reply");
    }
    static JSONObject times(List<Double> values) throws JSONException {
        JSONObject data=new JSONObject().put("received",values.size());
        if(!values.isEmpty()) {Collections.sort(values);data.put("p50_ms",values.get((values.size()-1)/2));data.put("p95_ms",values.get((int)Math.ceil(values.size()*.95)-1));}
        return data;
    }
    static void run(Activity activity,TextView output) {
        JSONObject result=new JSONObject();
        boolean outage=activity.getIntent().getBooleanExtra("dns_expect_block",false);
        int samples=outage?1:24,udpOk=0,tcpOk=0,udpErrors=0,tcpErrors=0;
        List<Double> udpTimes=new ArrayList<>(),tcpTimes=new ArrayList<>();
        try {
            ConnectivityManager manager=activity.getSystemService(ConnectivityManager.class);
            NetworkCapabilities caps=manager.getNetworkCapabilities(manager.getActiveNetwork());
            result.put("vpn",caps!=null&&caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN));
            android.net.LinkProperties links=manager.getLinkProperties(manager.getActiveNetwork());
            JSONArray servers=new JSONArray();if(links!=null)for(InetAddress server:links.getDnsServers())servers.put(server.getHostAddress());
            result.put("network_dns",servers);
            try(DatagramSocket socket=new DatagramSocket()) {
                socket.setSoTimeout(outage?2000:5000);
                for(int i=0;i<samples;i++) {
                    byte[] q=query(0x6100+i);InetAddress destination=InetAddress.getByAddress(i%2==0?new byte[]{1,1,1,1}:new byte[]{8,8,8,8});
                    long start=System.nanoTime();
                    try {
                        socket.send(new DatagramPacket(q,q.length,destination,53));
                        DatagramPacket reply=new DatagramPacket(new byte[4096],4096);socket.receive(reply);
                        validate(q,Arrays.copyOf(reply.getData(),reply.getLength()));
                        if(!reply.getAddress().equals(destination)||reply.getPort()!=53)throw new IOException("DNS source not restored");
                        udpOk++;udpTimes.add((System.nanoTime()-start)/1e6);
                    }catch(IOException error){udpErrors++;}
                }
            }
            for(int i=0;i<(outage?1:8);i++) {
                byte[] q=query(0x7100+i);long start=System.nanoTime();
                try(Socket socket=new Socket()) {
                    socket.connect(new InetSocketAddress(InetAddress.getByAddress(new byte[]{1,1,1,1}),53),3000);socket.setSoTimeout(5000);
                    DataOutputStream sent=new DataOutputStream(socket.getOutputStream());sent.writeShort(q.length);sent.write(q);sent.flush();
                    DataInputStream received=new DataInputStream(socket.getInputStream());int size=received.readUnsignedShort();
                    if(size>4096)throw new IOException("Oversized DNS reply");byte[] reply=new byte[size];received.readFully(reply);validate(q,reply);
                    tcpOk++;tcpTimes.add((System.nanoTime()-start)/1e6);
                }catch(IOException error){tcpErrors++;}
            }
            result.put("udp",times(udpTimes)).put("tcp",times(tcpTimes));
            result.put("udp_errors",udpErrors).put("tcp_errors",tcpErrors).put("outage",outage);
            result.put("passed",outage?(udpOk==0&&tcpOk==0&&udpErrors==1&&tcpErrors==1):(udpOk==24&&tcpOk==8&&udpErrors==0&&tcpErrors==0));
        }catch(Exception error){try{result.put("passed",false).put("error",error.toString());}catch(JSONException ignored){}}
        try(FileOutputStream file=activity.openFileOutput("dns-policy.json",0)){file.write(result.toString(2).getBytes(java.nio.charset.StandardCharsets.UTF_8));}catch(Exception ignored){}
        activity.runOnUiThread(()->output.setText(result.toString()));
    }
}
