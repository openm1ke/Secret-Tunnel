import json
from pathlib import Path
import queue
import secrets
import socket
import subprocess
import sys
import threading
import unittest

SCRIPT=Path(__file__).resolve().parents[1]/'guard-qa-udp-echo.py'


class Echo(unittest.TestCase):
    def test_echo_rejects_wrong_token_and_stops_with_same_size_ack(self):
        with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as reserve:
            reserve.bind(('127.0.0.1',0));port=reserve.getsockname()[1]
        token=secrets.token_hex(24)
        process=subprocess.Popen([sys.executable,str(SCRIPT),'--bind','127.0.0.1','--port',str(port),'--seconds','15','--token',token],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        lines=queue.Queue()
        threading.Thread(target=lambda:lines.put(process.stdout.readline()),daemon=True).start()
        try:
            self.assertEqual(json.loads(lines.get(timeout=5))['status'],'READY')
            with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as client:
                client.settimeout(.15);client.connect(('127.0.0.1',port))
                client.send(b'wrong-token|!stop')
                with self.assertRaises(socket.timeout):client.recv(2048)
                packet=(token+'|payload').encode()
                client.send(packet);self.assertEqual(client.recv(2048),packet)
                client.send((token+'|').encode()+b'x'*1201)
                with self.assertRaises(socket.timeout):client.recv(2048)
            stopped=subprocess.run([sys.executable,str(SCRIPT),'--stop','--bind','127.0.0.1','--port',str(port),'--token',token],capture_output=True,text=True,timeout=5)
            self.assertEqual(stopped.returncode,0,stopped.stderr)
            self.assertEqual(json.loads(stopped.stdout)['status'],'STOP_ACKNOWLEDGED')
            output,error=process.communicate(timeout=5)
            self.assertEqual(process.returncode,0,error)
            result=json.loads(output)
            self.assertEqual(result['status'],'STOPPED')
            self.assertEqual(result['accepted'],1)
            self.assertEqual(result['rejected'],2)
        finally:
            if process.poll() is None:process.kill();process.wait(5)
            process.stdout.close();process.stderr.close()


if __name__=='__main__':unittest.main()
