package dev.secrettunnel.probe;

import android.widget.TextView;
import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import org.json.JSONObject;

/** Explicit SOCKS DOMAIN fixture: never calls the Android name resolver for the target. */
final class SocksDomainProbe {
    private static byte[] target(String host,int port) throws Exception {
        byte[] name=host.getBytes(StandardCharsets.US_ASCII);
        ByteArrayOutputStream bytes=new ByteArrayOutputStream();
        bytes.write(3);bytes.write(name.length);bytes.write(name);bytes.write(port>>8);bytes.write(port);
        return bytes.toByteArray();
    }
    private static InetSocketAddress reply(DataInputStream input) throws Exception {
        if(input.readUnsignedByte()!=5)throw new IOException("Not SOCKS5");
        int status=input.readUnsignedByte();input.readUnsignedByte();
        if(status!=0)throw new IOException("SOCKS failure "+status);
        int type=input.readUnsignedByte();
        if(type!=1&&type!=4)throw new IOException("Non-numeric relay reply");
        byte[] address=new byte[type==1?4:16];input.readFully(address);
        return new InetSocketAddress(InetAddress.getByAddress(address),input.readUnsignedShort());
    }
    private static Socket control(int proxyPort) throws Exception {
        Socket socket=new Socket(Proxy.NO_PROXY);
        try {
            socket.connect(new InetSocketAddress(InetAddress.getByAddress(new byte[]{127,0,0,1}),proxyPort),5000);
            socket.setSoTimeout(10000);socket.getOutputStream().write(new byte[]{5,1,0});
            DataInputStream input=new DataInputStream(socket.getInputStream());
            if(input.readUnsignedByte()!=5||input.readUnsignedByte()!=0)throw new IOException("SOCKS auth");
            return socket;
        } catch(Exception error){socket.close();throw error;}
    }
    static void run(ProbeActivity activity,TextView output) {
        JSONObject result=new JSONObject();
        boolean outage=activity.getIntent().getBooleanExtra("socks_expect_block",false);
        boolean udpOnly=activity.getIntent().getBooleanExtra("socks_udp_only",false);
        String host=activity.getIntent().getStringExtra("socks_host");
        int port=activity.getIntent().getIntExtra("socks_target_port",0);
        int proxy=activity.getIntent().getIntExtra("socks_port",1080);
        int tcp=0,udp=0,tcpErrors=0,udpErrors=0;
        try {
            if(host==null||host.length()>253||port<1)throw new IOException("Missing fixture destination");
            result.put("host",host).put("outage",outage).put("udp_only",udpOnly).put("proxy_port",proxy);
            byte[] data="socks-domain-dns-fixture".getBytes(StandardCharsets.US_ASCII);
            for(int i=0;i<(udpOnly?0:outage?1:8);i++) {
                try(Socket socket=control(proxy)) {
                    OutputStream raw=socket.getOutputStream();raw.write(new byte[]{5,1,0});raw.write(target(host,port));
                    DataInputStream input=new DataInputStream(socket.getInputStream());reply(input);
                    if(outage){tcp++;continue;}
                    raw.write(data);byte[] echo=new byte[data.length];input.readFully(echo);
                    if(!Arrays.equals(data,echo))throw new IOException("Wrong TCP echo");tcp++;
                } catch(Exception failure){tcpErrors++;}
            }
            try(Socket socket=control(proxy);DatagramSocket datagrams=new DatagramSocket()) {
                OutputStream raw=socket.getOutputStream();raw.write(new byte[]{5,3,0,1,0,0,0,0,0,0});
                InetSocketAddress relay=reply(new DataInputStream(socket.getInputStream()));
                datagrams.setSoTimeout(6000);
                for(int i=0;i<(outage?1:16);i++) {
                    try {
                        ByteArrayOutputStream bytes=new ByteArrayOutputStream();bytes.write(new byte[]{0,0,0});bytes.write(target(host,port));bytes.write(data);
                        byte[] packet=bytes.toByteArray();datagrams.send(new DatagramPacket(packet,packet.length,relay));
                        DatagramPacket response=new DatagramPacket(new byte[4096],4096);datagrams.receive(response);
                        if(!response.getSocketAddress().equals(relay))throw new IOException("Wrong relay source");
                        DataInputStream input=new DataInputStream(new ByteArrayInputStream(response.getData(),0,response.getLength()));
                        input.skipBytes(3);int type=input.readUnsignedByte();
                        int address=type==1?4:type==4?16:type==3?input.readUnsignedByte():-1;
                        if(address<0)throw new IOException("Wrong reply address type");input.skipBytes(address);
                        if(input.readUnsignedShort()!=port)throw new IOException("Wrong reply source port");
                        byte[] echo=new byte[data.length];input.readFully(echo);
                        if(!Arrays.equals(echo,data)||input.available()!=0)throw new IOException("Wrong UDP echo");udp++;
                    } catch(Exception failure){udpErrors++;}
                }
            }
            result.put("tcp",tcp).put("udp",udp).put("tcp_errors",tcpErrors).put("udp_errors",udpErrors);
            result.put("passed",outage?tcp==0&&udp==0&&(udpOnly||tcpErrors==1)&&udpErrors==1:tcp==(udpOnly?0:8)&&udp==16&&tcpErrors==0&&udpErrors==0);
        } catch(Exception error){try{result.put("error",error.getClass().getSimpleName()+": "+error.getMessage()).put("passed",false);}catch(Exception ignored){}}
        try(FileOutputStream file=activity.openFileOutput("socks-domain.json",0)){file.write(result.toString().getBytes(StandardCharsets.UTF_8));}catch(Exception ignored){}
        String display=result.toString();activity.runOnUiThread(()->output.setText(display));
    }
}
