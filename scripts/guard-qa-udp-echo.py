#!/usr/bin/env python3
"""Temporary token-gated UDP echo on an owned QA server; no installation."""
import argparse
import hmac
import ipaddress
import json
import os
import socket
import time


def serve(bind,port,token,seconds):
    ip=ipaddress.ip_address(bind)
    prefix=(token+'|').encode('ascii')
    if not 16<=len(token)<=96 or any(c.isspace() for c in token):
        raise ValueError('Use a random ASCII token of 16..96 characters without whitespace')
    if not 1024<=port<=65535 or not 1<=seconds<=900:
        raise ValueError('Use an unprivileged port and a lifetime of at most 900 seconds')
    accepted=rejected=0;window=time.monotonic();quota=0
    with socket.socket(socket.AF_INET6 if ip.version==6 else socket.AF_INET,socket.SOCK_DGRAM) as server:
        server.bind((str(ip),port));server.settimeout(.2)
        print(json.dumps({'status':'READY','port':port,'pid':os.getpid(),'lifetime_seconds':seconds}),flush=True)
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            try:body,peer=server.recvfrom(65535)
            except socket.timeout:continue
            if hmac.compare_digest(body,prefix+b'!stop'):
                # The acknowledgement has the same size, with no amplification.
                server.sendto(prefix+b'!done',peer)
                break
            now=time.monotonic()
            if now-window>=1:window=now;quota=0
            if len(body)>1200 or not hmac.compare_digest(body[:len(prefix)],prefix) or quota>=500:
                rejected+=1;continue
            quota+=1;server.sendto(body,peer);accepted+=1
    return {'status':'STOPPED','accepted':accepted,'rejected':rejected}


def stop(bind,port,token):
    ip=ipaddress.ip_address(bind)
    if not 1024<=port<=65535 or not 16<=len(token)<=96 or any(c.isspace() for c in token):
        raise ValueError('Use the same unprivileged port and disposable token as the echo server')
    prefix=(token+'|').encode('ascii')
    with socket.socket(socket.AF_INET6 if ip.version==6 else socket.AF_INET,socket.SOCK_DGRAM) as client:
        client.settimeout(3);client.connect((str(ip),port))
        client.send(prefix+b'!stop')
        if not hmac.compare_digest(client.recv(1200),prefix+b'!done'):
            raise ValueError('Echo stop was not acknowledged')
    return {'status':'STOP_ACKNOWLEDGED'}


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bind',default='127.0.0.1',help='Numeric address already assigned to your server')
    parser.add_argument('--port',type=int,default=53454)
    parser.add_argument('--token',required=True,help='Random disposable token; never an SSH password/key')
    parser.add_argument('--seconds',type=int,default=600)
    parser.add_argument('--stop',action='store_true',help='Stop this temporary echo with its disposable token')
    args=parser.parse_args()
    try:print(json.dumps(stop(args.bind,args.port,args.token) if args.stop else serve(args.bind,args.port,args.token,args.seconds)))
    except KeyboardInterrupt:print(json.dumps({'status':'INTERRUPTED'}))
