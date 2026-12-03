fn main() {
    let output=std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("windows-guard-manifest.json");
    let mut manifest=std::collections::BTreeMap::new();
    let root=std::path::Path::new("resources/proxybridge");
    let names=["ProxyBridge_CLI.exe","ProxyBridgeCore.dll","WinDivert.dll","WinDivert64.sys","source-revision.txt","LICENSE.ProxyBridge.txt","LICENSE.WinDivert.txt"];
    for name in names {
        use sha2::Digest;
        let path=root.join(name);
        println!("cargo:rerun-if-changed={}",path.display());
        if let Ok(bytes)=std::fs::read(path) {manifest.insert(name,format!("{:x}",sha2::Sha256::digest(bytes)));}
    }
    std::fs::write(output,serde_json::to_vec(&manifest).unwrap()).unwrap();
    tauri_build::build()
}
