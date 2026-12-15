#!/usr/bin/env python3
"""Render the SVG brand master. Requires librsvg (rsvg-convert) and Tauri CLI."""
from pathlib import Path
import copy
import shutil
import subprocess
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
NS = {'s': 'http://www.w3.org/2000/svg'}
ET.register_namespace('', NS['s'])
master = ET.parse(ROOT/'design/logo.svg').getroot()
out = ROOT/'output/brand'
out.mkdir(parents=True, exist_ok=True)


def render(tree, destination, size):
    svg = ET.tostring(tree, encoding='unicode')
    subprocess.run(['rsvg-convert','-w',str(size),'-h',str(size),'-o',str(destination)], input=svg, text=True, check=True)


opaque = copy.deepcopy(master)
opaque.find('s:rect',NS).set('rx','0')
render(opaque, ROOT/'design/app-icon-1024.png', 1024)
render(master, ROOT/'design/app-icon-desktop-1024.png', 1024)
subprocess.run(['npx','tauri','icon',str(ROOT/'design/app-icon-desktop-1024.png'),'--output',str(out/'tauri')],cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
# Preserve the repository's asset inventory; don't add unused Tauri mobile projects.
for path in (ROOT/'src-tauri/icons').rglob('*'):
    generated = out/'tauri'/path.relative_to(ROOT/'src-tauri/icons')
    if path.is_file() and generated.is_file():shutil.copyfile(generated,path)
shutil.copyfile(ROOT/'design/app-icon-desktop-1024.png',ROOT/'src-tauri/icons/icon-source.png')
for path in (ROOT/'src-tauri/icons/AppIcon.iconset').glob('*.png'):
    import re
    match=re.search(r'icon_(\d+)x\d+(@2x)?',path.name)
    if match:render(master,path,int(match[1])*(2 if match[2] else 1))
render(master, ROOT/'src/assets/app-icon.png', 256)
render(opaque, ROOT/'ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon.png', 1024)
shutil.copyfile(ROOT/'design/logo.svg',ROOT/'site/assets/logo.svg')
render(master, ROOT/'site/assets/icon-512.png',512)
render(opaque, ROOT/'site/assets/apple-touch-icon.png',180)
for name,level in [('off',0),('connect-1',.25),('connect-2',.6),('connect-3',1),('on',1)]:
    frame=copy.deepcopy(master)
    frame.remove(frame.find('s:rect',NS))
    frame.set('viewBox','72 88 368 368')
    frame.find('.//s:circle[@id="halo"]',NS).set('opacity',str(level))
    light=frame.find('.//s:path[@id="light"]',NS)
    light.set('fill','#ffe3ad' if level else '#8595a8')
    light.set('opacity',str(max(.4,level)))
    (ROOT/f'design/tray/tray-{name}.svg').write_text(ET.tostring(frame,encoding='unicode')+'\n')
    render(frame,ROOT/f'src-tauri/icons/tray-{name}.png',64)
# Android adaptive foreground has its own safe zone; legacy launchers get the opaque master.
foreground=copy.deepcopy(master)
foreground.remove(foreground.find('s:rect',NS))
render(foreground,out/'launcher_foreground.png',432)
for density,size in [('mdpi',48),('hdpi',72),('xhdpi',96),('xxhdpi',144),('xxxhdpi',192)]:
    directory=ROOT/f'android/app/src/main/res/mipmap-{density}'
    directory.mkdir(exist_ok=True)
    render(opaque,directory/'ic_launcher.png',size)
    if (directory/'ic_launcher_round.png').exists():render(master,directory/'ic_launcher_round.png',size)
print('Rendered brand master and platform/tray assets; outputs in output/brand')

banner=ET.Element('{http://www.w3.org/2000/svg}svg',{'viewBox':'0 0 512 288'})
ET.SubElement(banner,'{http://www.w3.org/2000/svg}rect',{'width':'512','height':'288','fill':'#172232'})
banner.append(copy.deepcopy(master.find('s:defs',NS)))
mark=copy.deepcopy(master.find('s:g',NS));mark.set('transform','translate(5,-16) scale(.52)');banner.append(mark)
for title,y in [('Secret',128),('Tunnel',174)]:
    text=ET.SubElement(banner,'{http://www.w3.org/2000/svg}text',{'x':'258','y':str(y),'fill':'#e5eaf2','font-family':'sans-serif','font-size':'38','font-weight':'600'})
    text.text=title
subprocess.run(['rsvg-convert','-w','320','-h','180','-o',str(ROOT/'android/app/src/tv/res/drawable-xhdpi/tv_banner.png')],input=ET.tostring(banner,encoding='unicode'),text=True,check=True)
