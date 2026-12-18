use base64::{engine::general_purpose::STANDARD, Engine};
use secret_tunnel_core::terminal;
use serde_json::{json, Value};
use std::{
    thread::sleep,
    time::{Duration, Instant},
};
fn action(value:Value)->Value {
    let raw=json!({"version":1,"action":{"op":"action","request":value}}).to_string();
    let reply:Value=serde_json::from_str(&terminal::dispatch_endpoint("",&raw)).unwrap();
    assert_eq!(reply["status"],"ok","{reply}");reply["value"].clone()
}

struct Shell {
    id: String,
    ack: u64,
    text: String,
}
impl Drop for Shell {
    fn drop(&mut self) {
        let _ = terminal::action_json(&json!({"op":"close","id":self.id}).to_string());
    }
}
impl Shell {
    fn open(config: &Value, n: u32) -> Self {
        let id = format!("{:032x}", std::process::id() as u128 * 256 + n as u128);
        let reply:Value=serde_json::from_str(&terminal::dispatch_endpoint(&config.to_string(),&json!({"version":1,"action":{"op":"open","id":id,"size":{"cols":91,"rows":31}}}).to_string())).unwrap();
        assert_eq!(reply["status"],"ok","{reply}");
        let mut s = Self {
            id,
            ack: 0,
            text: String::new(),
        };
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            let f = s.poll();
            if f["phase"] == "ready" {
                break;
            }
            assert_eq!(f["phase"], "connecting", "{f}");
            assert!(Instant::now() < deadline);
            sleep(Duration::from_millis(20));
        }
        s
    }
    fn poll(&mut self) -> Value {
        let v = action(json!({"op":"poll","id":self.id,"ack":self.ack}));
        self.text.push_str(&String::from_utf8_lossy(
            &STANDARD.decode(v["data"].as_str().unwrap()).unwrap(),
        ));
        self.ack = v["next"].as_u64().unwrap();
        v
    }
    fn input(&self, text: &str) {
        action(json!({"op":"input","id":self.id,"data":STANDARD.encode(text.as_bytes())}));
    }
    fn until(&mut self, marker: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.text.contains(marker) {
            let f = self.poll();
            assert!(
                Instant::now() < deadline,
                "missing {marker}; {f}; {}",
                self.text
            );
            sleep(Duration::from_millis(20));
        }
    }
}
#[test]
#[ignore = "Requires a disposable pinned local Ubuntu SSH account"]
fn real_pty_direct_jump_resize_interrupt_utf8_idle_exit() {
    let config: Value = serde_json::from_str(
        &std::fs::read_to_string(std::env::var("ST_TERMINAL_QA").unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(config["host"], "127.0.0.1");
    assert!(config["user"].as_str().unwrap().starts_with("stterminalqa"));
    for (n, endpoint) in [config.clone(), {
        let mut v = config.clone();
        v["port"] = 22.into();
        v["ssh_jumps"] = json!([config.clone()]);
        v
    }]
    .iter()
    .enumerate()
    {
        let started = Instant::now();
        let mut s = Shell::open(endpoint, n as u32);
        println!("PTY route {} ready in {:?}", n, started.elapsed());
        s.input("stty -echo; printf '\\nPTY=%s TERM=%s\\n' \"$(test -t 0 && echo YES)\" \"$TERM\"; stty size\r");
        s.until("PTY=YES TERM=xterm-256color");
        s.until("31 91");
        action(json!({"op":"resize","id":s.id,"size":{"cols":101,"rows":37}}));
        s.input("stty size; printf '\\033[31mПривет 🌍\\033[0m\\n'; cd /tmp; pwd\r");
        s.until("37 101");
        s.until("Привет 🌍");
        s.until("/tmp");
        assert!(s.text.contains("\x1b[31m"));
        s.input("sleep 30\r");
        sleep(Duration::from_millis(200));
        s.input("\x03");
        s.input("printf 'INTERRUPT_%s\\n' OK\r");
        s.until("INTERRUPT_OK");
        s.input("read -r hidden; printf 'SECRET_%s\\n' READ\r");
        sleep(Duration::from_millis(100));
        s.input("not-to-be-echoed\r");
        s.until("SECRET_READ");
        assert!(!s.text.contains("not-to-be-echoed"));
        s.input("top\r");
        sleep(Duration::from_millis(500));
        s.poll();
        s.input("q");
        sleep(Duration::from_millis(300));
        s.input("printf 'TOP_%s\\n' DONE\r");
        s.until("TOP_DONE");
        s.input(
            "python3 -c \"import sys; sys.stdout.write('0123456789'*20000); print('BULK_END')\"\r",
        );
        sleep(Duration::from_millis(300));
        let before = s.text.len();
        s.until("BULK_END");
        assert_eq!(s.text[before..].matches("0123456789").count(), 20000);
        s.input("yes BACKPRESSURE\r");
        sleep(Duration::from_millis(300));
        s.input("\x03");
        sleep(Duration::from_millis(150));
        s.input("printf 'PRESSURE_%s\\n' RECOVERED\r");
        s.until("PRESSURE_RECOVERED");
        if n == 0 {
            let until = Instant::now() + Duration::from_secs(35);
            while Instant::now() < until {
                s.poll();
                sleep(Duration::from_millis(200));
            }
            s.input("printf 'IDLE_%s\\n' ALIVE\r");
            s.until("IDLE_ALIVE");
        }
        s.input("exit 7\r");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let f = s.poll();
            if f["phase"] == "closed" {
                assert_eq!(f["exit_code"], 7);
                break;
            }
            assert!(Instant::now() < deadline, "{f}");
            sleep(Duration::from_millis(20));
        }
    }
    let id = format!("{:032x}", std::process::id() as u128 * 256 + 30);
    action(json!({"op":"close","id":id}));
    let v: Value = serde_json::from_str(&terminal::open_json(
        &config.to_string(),
        &json!({"id":id,"size":{"cols":80,"rows":24}}).to_string(),
    ))
    .unwrap();
    assert!(v.get("error").is_some());
    let mut wrong = config;
    wrong["host_key_sha256"] = format!("SHA256:{}", "A".repeat(43)).into();
    let id = format!("{:032x}", std::process::id() as u128 * 256 + 31);
    let _: Value = serde_json::from_str(&terminal::open_json(
        &wrong.to_string(),
        &json!({"id":id,"size":{"cols":80,"rows":24}}).to_string(),
    ))
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let f = action(json!({"op":"status","id":id}));
        if f["phase"] == "failed" {
            break;
        }
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(20));
    }
    action(json!({"op":"close","id":id}));
}
