#!/usr/bin/env python3
"""Build a versioned Android AAR and Apple XCFramework without shipping the UI."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
KT = ROOT / 'android/app/src/main/java/dev/secrettunnel/android'
VERSION = json.loads((ROOT / 'package.json').read_text())['version']
CONTRACT = json.loads((ROOT / 'tools/bindings/contract.json').read_text())


def run(*args, **kwargs):
    subprocess.run(list(map(str, args)), check=True, **kwargs)


def packed(files):
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, 'w') as archive:
        for name, data in sorted(files.items()):
            item = zipfile.ZipInfo(name)
            item.external_attr = 0o100644 << 16
            archive.writestr(item, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)
    return stream.getvalue()


def files(root):
    return {p.relative_to(root).as_posix():p.read_bytes() for p in root.rglob('*') if p.is_file()}


def android(tmp, output):
    # Use the same compiler artifacts Gradle resolved for the app, offline.
    cache = Path(os.environ.get('GRADLE_USER_HOME',Path.home()/'.gradle'))/'caches/modules-2/files-2.1'
    def jar(group, name, version):
        matches = list((cache/group/name/version).glob(f'*/{name}-{version}.jar'))
        if len(matches)!=1:
            raise RuntimeError(f'Expected one locally resolved {name} {version}; build Android first')
        return str(matches[0])
    compiler = [jar('org.jetbrains.kotlin',name,'2.4.21') for name in
                ('kotlin-stdlib','kotlin-compiler-embeddable','kotlin-script-runtime','kotlin-daemon-embeddable')]
    compiler += [jar('org.jetbrains.kotlin','kotlin-reflect','2.3.21'),
                 jar('org.jetbrains.kotlinx','kotlinx-coroutines-core-jvm','1.9.0'),
                 jar('org.jetbrains','annotations','13.0')]
    sdk = Path(os.environ['ANDROID_HOME'])/'platforms/android-37.0/android.jar'
    def compile_kt(destination, sources, deps=()):
        run(Path(os.environ['JAVA_HOME'])/'bin/java','-cp',os.pathsep.join(compiler),
            'org.jetbrains.kotlin.cli.jvm.K2JVMCompiler','-no-stdlib','-no-reflect','-jvm-target','17',
            '-classpath',os.pathsep.join(map(str,[sdk,compiler[0],*deps])),'-d',destination,*sources)
    bridge = tmp/'NativeBridge.kt'
    methods = [line.replace('    fun ','    override external fun ') for line in
               (KT/'CoreNativeTransport.generated.kt').read_text().splitlines() if line.startswith('    fun ')]
    bridge.write_text('package dev.secrettunnel.android\nobject NativeBridge:CoreNativeTransport {\n'
                      '    init {System.loadLibrary("secret_tunnel_android")}\n    fun requireAvailable() {}\n'
                      + '\n'.join(methods)+'\n}\n')
    classes = tmp/'classes'
    compile_kt(classes,[bridge,KT/'CoreModels.generated.kt',KT/'CoreNativeTransport.generated.kt',KT/'ServerApi.kt'])
    jarfile = tmp/'classes.jar'
    jarfile.write_bytes(packed(files(classes)))
    compile_kt(tmp/'sample',[ROOT/'tools/bindings/examples/Monitor.kt'],[jarfile])
    content = {'classes.jar':jarfile.read_bytes(),
               'AndroidManifest.xml':b'<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="dev.secrettunnel.core"><uses-sdk android:minSdkVersion="26"/><uses-permission android:name="android.permission.INTERNET"/></manifest>',
               'proguard.txt':b'-keep class dev.secrettunnel.android.NativeBridge { *; }\n-keepclassmembers class * implements dev.secrettunnel.android.CoreSessionCallback { *; }\n-keepclassmembers class * implements dev.secrettunnel.android.DriveSnapshotCallback { *; }\n'}
    for abi in ('arm64-v8a','armeabi-v7a','x86_64'):
        name=abi+'/libsecret_tunnel_android.so'
        data=(ROOT/'android/app/src/main/jniLibs'/name).read_bytes()
        for f in CONTRACT['bridge']:
            if ('Java_dev_secrettunnel_android_NativeBridge_'+f['kotlin']).encode()+b'\0' not in data:
                raise RuntimeError(f'Missing JNI symbol {abi} {f["kotlin"]}')
        content['jni/'+name]=data
    (output/'SecretTunnelCore.aar').write_bytes(packed(content))


def apple(tmp,output,target):
    headers = ROOT/'ios/native/include'
    framework = output/'SecretTunnelCore.xcframework'
    args=[]
    for arch in ('aarch64-apple-ios','aarch64-apple-ios-sim'):
        lib=target/arch/'release/libsecret_tunnel_ios.a'
        args.extend(['-library',lib,'-headers',headers])
    run('xcodebuild','-create-xcframework',*args,'-output',framework)
    swift=output/'Swift'
    swift.mkdir()
    for name in ('CoreModels.generated','CoreNativeWire.generated','CoreError','ServerApi','TerminalApi',
                 'TunnelApi','CoreSessionEvents','CoreRecovery','ProviderRecoveryLoop'):
        shutil.copyfile(ROOT/f'ios/Shared/{name}.swift',swift/f'{name}.swift')
    for name in ('DriveApi','DriveEvents'):
        shutil.copyfile(ROOT/f'ios/App/{name}.swift',swift/f'{name}.swift')
    for sdk,triple,folder in [('iphoneos','arm64-apple-ios15.0','ios-arm64'),
                              ('iphonesimulator','arm64-apple-ios15.0-simulator','ios-arm64-simulator')]:
        root=framework/folder
        sysroot=subprocess.check_output(['xcrun','--sdk',sdk,'--show-sdk-path'],text=True).strip()
        run('xcrun','--sdk',sdk,'swiftc','-emit-library','-swift-version','5','-target',triple,'-sdk',sysroot,
            '-import-objc-header',root/'Headers/secret_tunnel_ios.h',*sorted(swift.glob('*.swift')),
            ROOT/'tools/bindings/examples/Monitor.swift',root/'libsecret_tunnel_ios.a',
            '-framework','Security','-framework','SystemConfiguration','-liconv','-lresolv','-o',tmp/(sdk+'.dylib'))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output',type=Path,help='Path for the SDK zip')
    parser.add_argument('--ios-target',type=Path,default=ROOT/'ios/native/target')
    parser.add_argument('--reuse',action='store_true',help='Use local outputs from matching source (development only)')
    args=parser.parse_args()
    os.chdir(ROOT)
    run('python3','scripts/generate-core-bindings.py','--check')
    target=args.ios_target.resolve()
    os.environ['IPHONEOS_DEPLOYMENT_TARGET']='15.0'
    if not args.reuse:
        run('cargo','build','--manifest-path','ios/native/Cargo.toml','--target-dir',target,
            '--target','aarch64-apple-ios','--target','aarch64-apple-ios-sim','--locked','--release')
        run('bash','scripts/build-android.sh',env={**os.environ,'ANDROID_BUILD_TYPE':'debug','ST_ANDROID_LOCAL_TEST':'1'})
    with tempfile.TemporaryDirectory() as work:
        tmp=Path(work)
        output=tmp/'SDK'
        output.mkdir()
        android(tmp,output)
        apple(tmp,output,target)
        shutil.copytree(ROOT/'tools/bindings/examples',output/'examples')
        shutil.copyfile(ROOT/'LICENSE',output/'LICENSE')
        shutil.copyfile(ROOT/'docs/development/NATIVE-SDK.md',output/'README.md')
        shutil.copytree(ROOT/'android/app/src/main/assets/licenses/rust',output/'licenses')
        shutil.copyfile(ROOT/'android/app/src/main/assets/licenses/rust-dependencies.json',output/'rust-dependencies.json')
        content=files(output)
        manifest={'version':VERSION,'api':CONTRACT['version'],'reused':args.reuse,
                  'files':{k:hashlib.sha256(v).hexdigest() for k,v in content.items()}}
        content['manifest.json']=(json.dumps(manifest,sort_keys=True,indent=2)+'\n').encode()
        dest=args.output or ROOT/f'artifacts/core-sdk/secret-tunnel-native-{VERSION}.zip'
        dest.parent.mkdir(parents=True,exist_ok=True)
        dest.write_bytes(packed(content))
        print(dest,hashlib.sha256(dest.read_bytes()).hexdigest())


if __name__=='__main__':
    main()
