#!/usr/bin/env python3
"""Generate bounded wire DTO codecs and native declarations from selected Rust types.

This is deliberately not a general Rust parser: unsupported syntax/types fail the
check instead of being guessed. Domain commands, UI and OS ownership stay separate.
"""
import argparse
import json
from pathlib import Path
import re
import sys

ROOT=Path(__file__).resolve().parents[1]
CONTRACT=ROOT/'tools/bindings/contract.json'


def snake(value):
    return re.sub(r'(?<!^)(?=[A-Z])','_',value).lower()


def camel(value):
    pieces=value.split('_');return pieces[0]+''.join(p[:1].upper()+p[1:] for p in pieces[1:])


def split_fields(body):
    depth=0;start=0
    for n,ch in enumerate(body):
        if ch in '<[(':depth+=1
        elif ch in '>])':depth-=1
        elif ch==',' and depth==0:
            if body[start:n].strip():yield body[start:n].strip()
            start=n+1
    if depth:raise ValueError('Unbalanced wire type')
    if body[start:].strip():yield body[start:].strip()


def parse_model(model,source):
    # Selected declaration bodies have no strings containing comment delimiters.
    source=re.sub(r'^\s*//.*$','',source,flags=re.M)
    match=re.search(r'\bpub\s+(struct|enum)\s+'+re.escape(model['rust'])+r'\s*\{',source)
    if not match:raise ValueError('Missing public wire declaration: '+model['rust'])
    prefix=re.search(r'((?:#\[[^]]*\]\s*)+)$',source[:match.start()])
    attrs=re.findall(r'#\[[^]]*\]',prefix[1]) if prefix else []
    for attr in attrs:
        if attr.startswith('#[serde') and attr not in ('#[serde(rename_all = "snake_case")]', '#[serde(deny_unknown_fields)]'):
            raise ValueError('Unsupported wire declaration adapter: '+attr)
    snake_cases='#[serde(rename_all = "snake_case")]' in attrs
    start=match.end();depth=1;end=start
    while depth and end<len(source):
        if source[end]=='{':depth+=1
        elif source[end]=='}':depth-=1
        end+=1
    if depth:raise ValueError('Unclosed declaration')
    result={**model,'kind':match.group(1)}
    if result['kind']=='enum':
        cases=[]
        for chunk in split_fields(source[start:end-1]):
            for attr in re.findall(r'#\[[^]]*\]',chunk):
                if attr != '#[default]' and not re.fullmatch(r'#\[serde\(rename\s*=\s*"[^"\n]+"\)\]',attr):
                    raise ValueError('Unsupported enum variant adapter: '+attr)
            value=re.sub(r'#\[[^]]*\]','',chunk).strip()
            if not re.fullmatch(r'[A-Z]\w*',value):raise ValueError('Only fieldless wire enums are supported: '+value)
            rename=re.search(r'rename\s*=\s*"([^"]+)"',chunk)
            cases.append({'rust':value,'wire':rename.group(1) if rename else (snake(value) if snake_cases else value),'swift':model.get('swift_cases',{}).get(value,value[:1].lower()+value[1:]),'default':'#[default]' in chunk})
        result['cases']=cases
    else:
        fields=[]
        for chunk in split_fields(source[start:end-1]):
            attrs=re.findall(r'#\[[^]]*\]',chunk)
            clean=re.sub(r'#\[[^]]*\]','',chunk).strip()
            item=re.fullmatch(r'pub\s+(\w+)\s*:\s*([\w:<> ]+)',clean)
            if not item:raise ValueError('Unsupported wire field: '+clean)
            if any('rename' in attr or 'flatten' in attr or 'with' in attr for attr in attrs):raise ValueError('Wire field adapter requires explicit generator support')
            fields.append({'wire':item[1],'name':camel(item[1]),'type':item[2].replace(' ',''),'default':any(re.search(r'\bdefault\s*[,)]',attr) for attr in attrs)})
        result['fields']=fields
    return result


def models(contract):
    return [parse_model(m,(ROOT/m['source']).read_text(encoding='utf-8')) for m in contract['models']]


def inner(value):
    return value[7:-1] if value.startswith('Option<') and value.endswith('>') else None


def reference(value,all_models):
    found=[m for m in all_models if m['rust']==value]
    if len(found)!=1:raise ValueError('Unsupported/ambiguous Rust wire type: '+value)
    return found[0]


def typename(value,lang,all_models):
    optional=inner(value)
    if optional:return typename(optional,lang,all_models)+'?'
    if value.startswith('Vec<') and value.endswith('>'):
        item=reference(value[4:-1],all_models)['name']
        return f'List<{item}>' if lang=='kotlin' else f'[{item}]'
    types={'f64':('Double','Double'),'String':('String','String'),'Ipv4Addr':('String','String'),'bool':('Boolean','Bool'),'u8':('Int','UInt8'),'u16':('Int','UInt16'),'u32':('Long','UInt32'),'u64':('Long','UInt64'),'usize':('Int','Int')}
    if value in types:return types[value][lang=='swift']
    return reference(value,all_models)['name']


def default(value,lang,all_models):
    if inner(value):return 'null' if lang=='kotlin' else 'nil'
    if value=='bool':return 'false'
    if value in ('u8','u16','u32','u64','usize'):return '0'
    if value=='String':return '""'
    model=reference(value,all_models)
    case=next((c for c in model.get('cases',[]) if c['default']),None)
    if not case:raise ValueError('Unsupported serde default for '+value)
    return model['name']+'.'+case['wire'].upper() if lang=='kotlin' else '.'+case['swift']


def kt_read(field,all_models):
    key=json.dumps(field['wire']);t=field['type'];opt=inner(t)
    if opt:
        other={**field,'type':opt,'default':False}
        return f'if(!v.has({key})||v.isNull({key})) null else '+kt_read(other,all_models)
    scalar={'String':f'CoreWire.string(v,{key})','Ipv4Addr':f'CoreWire.string(v,{key})','bool':f'CoreWire.boolean(v,{key})','u8':f'CoreWire.integer(v,{key},255).toInt()','u16':f'CoreWire.integer(v,{key},65535).toInt()','usize':f'CoreWire.integer(v,{key},Int.MAX_VALUE.toLong()).toInt()','u32':f'CoreWire.integer(v,{key},4294967295L)','u64':f'CoreWire.integer(v,{key},Long.MAX_VALUE)'}
    if t.startswith('Vec<') and t.endswith('>'):
        item=reference(t[4:-1],all_models)['name']
        result=f'v.getJSONArray({key}).let {{ a -> List(a.length()) {{ i -> {item}.decode(a.getJSONObject(i)) }} }}'
    elif t=='f64':result=f'v.get({key}).let {{ require(it is Number);it.toDouble().also {{ n -> require(n.isFinite()) }} }}'
    elif t in scalar:result=scalar[t]
    else:
        model=reference(t,all_models)
        result=f'{model["name"]}.fromWire(CoreWire.string(v,{key}))' if model['kind']=='enum' else f'{model["name"]}.decode(v.getJSONObject({key}))'
    if field['default']:result=f'if(!v.has({key})) {default(t,"kotlin",all_models)} else {result}'
    return result


def kt_write(t,value,all_models):
    opt=inner(t)
    if opt:return f'{value}?.let {{ '+kt_write(opt,'it',all_models)+' } ?: JSONObject.NULL'
    if t.startswith('Vec<'):return f'org.json.JSONArray({value}.map {{ it.json() }})'
    if t in ('f64','String','Ipv4Addr','bool','u8','u16','u32','u64','usize'):return value
    model=reference(t,all_models);return value+('.wire' if model['kind']=='enum' else '.json()')


def kotlin(contract,all_models):
    out=['// Generated by scripts/generate-core-bindings.py. Edit Rust declarations/contract metadata.',f'package {contract["kotlin_package"]}','','import org.json.JSONObject','','internal object CoreWire {',f'    const val VERSION={contract["version"]}',
         '    fun string(v:JSONObject,key:String)=v.get(key).let{require(it is String);it}',
         '    fun boolean(v:JSONObject,key:String)=v.get(key).let{require(it is Boolean);it}',
         '    fun integer(v:JSONObject,key:String,max:Long):Long {val n=v.get(key);require(n is Int||n is Long);return (n as Number).toLong().also{require(it>=0&&it<=max)}}','}']
    for model in all_models:
        name=model['name']
        if model['kind']=='enum':
            out += ['',f'enum class {name}(val wire:String) {{',',\n'.join('    '+c['wire'].upper()+'('+json.dumps(c['wire'])+')' for c in model['cases'])+';',f'    companion object {{fun fromWire(value:String):{name}=entries.firstOrNull{{it.wire==value}}?:error("Invalid {name}")}}','}']
        else:
            fields=model['fields'];out += ['',f'data class {name}(', ',\n'.join(f'    val {f["name"]}:{typename(f["type"],"kotlin",all_models)}' for f in fields),') {']
            out += ['    fun json():JSONObject=JSONObject()'+''.join(f'.put({json.dumps(f["wire"])},{kt_write(f["type"],f["name"],all_models)})' for f in fields),'    companion object {',f'        fun decode(raw:String):{name}=decode(JSONObject(raw))',f'        fun decode(v:JSONObject):{name} {{']
            if 'root_version' in model:out += [f'            require(CoreWire.integer(v,"version",65535)=={model["root_version"]}L)']
            out += [f'            return {name}(',',\n'.join('                '+kt_read(f,all_models) for f in fields),'            )','        }','    }','}']
    return '\n'.join(out)+'\n'


def swift(contract,all_models):
    out=['// Generated by scripts/generate-core-bindings.py. Edit Rust declarations/contract metadata.','import Foundation','','enum CoreWire {',f'    static let version:UInt16={contract["version"]}','    static var decoder:JSONDecoder {let d=JSONDecoder();d.keyDecodingStrategy = .convertFromSnakeCase;return d}','    static var encoder:JSONEncoder {let e=JSONEncoder();e.keyEncodingStrategy = .convertToSnakeCase;return e}','}']
    for model in all_models:
        name=model['name']
        if model['kind']=='enum':out += ['',f'enum {name}:String,Codable,CaseIterable {{']+[f'    case {c["swift"]}={json.dumps(c["wire"])}' for c in model['cases']]+['}'];continue
        fields=model['fields'];out += ['',f'struct {name}:Codable {{']+[f'    let {f["name"]}:{typename(f["type"],"swift",all_models)}' for f in fields]
        if any(f['default'] or f['type']=='usize' for f in fields) or 'root_version' in model:
            out += ['    enum CodingKeys:String,CodingKey {case '+','.join(f['name'] for f in fields)+'}', '    init('+','.join(f'{f["name"]}:{typename(f["type"],"swift",all_models)}' +(' = '+default(f['type'],'swift',all_models) if f['default'] or inner(f['type']) else '') for f in fields)+') {']
            out += [f'        self.{f["name"]}={f["name"]}' for f in fields]+['    }','    init(from decoder:Decoder)throws {','        let c=try decoder.container(keyedBy:CodingKeys.self)']
            for f in fields:
                t=f['type'];opt=inner(t);typ=typename(opt or t,'swift',all_models);key=f['name']
                expr=f'try c.decodeIfPresent({typ}.self,forKey:.{key})' if opt else f'try c.decode({typ}.self,forKey:.{key})'
                if f['default'] and not opt:expr=f'c.contains(.{key}) ? '+expr+' : '+default(t,'swift',all_models)
                out += [f'        {key}={expr}']
                if t=='usize':out += [f'        guard {key}>=0 else {{throw DecodingError.dataCorrupted(.init(codingPath:decoder.codingPath,debugDescription:"Negative unsigned counter"))}}']
            if 'root_version' in model:out += [f'        guard version=={model["root_version"]} else {{throw DecodingError.dataCorrupted(.init(codingPath:decoder.codingPath,debugDescription:"Unsupported snapshot version"))}}']
            out += ['    }']
        out += ['}']
    return '\n'.join(out)+'\n'


def bridge(contract):
    kt=['// Generated by scripts/generate-core-bindings.py.',f'package {contract["kotlin_package"]}','','interface CoreNativeTransport {']
    types={'string':'String','object':'Any','object_nullable':'Any?','handle':'Long','void':'Unit'}
    for f in contract['bridge']:kt += ['    fun '+f['kotlin']+'('+','.join(n+':'+types[t] for n,t in f['args'])+'):'+types[f['return']]]
    kt += ['}']
    for typ,method in contract['callbacks']:kt += [f'interface {typ} {{fun {method}(raw:String)}}']
    header=['// Generated by scripts/generate-core-bindings.py.','#ifndef SECRET_TUNNEL_CORE_API_GENERATED_H','#define SECRET_TUNNEL_CORE_API_GENERATED_H','#include <stdint.h>','#ifdef __cplusplus','extern "C" {','#endif','// Returned char* is owned: release with st_ios_free.','// Callback UTF-8 is borrowed. Copy/enqueue only; do not unsubscribe from a callback.','// Unobserve joins callbacks before releasing the platform context.']
    ctype={'string':'const char *','handle':'uint64_t ','context':'void *','callback':'void (*{name})(const char *, void *)'}
    for f in contract['bridge']:
        args=[ctype[t].format(name=n) if t=='callback' else ctype[t]+n for n,t in f['c_args']]
        ret={'string':'char *','handle':'uint64_t ','void':'void '}[f['c_return']]
        header += [ret+f['c']+'('+', '.join(args)+');']
    header += ['void st_ios_free(char *value);','#ifdef __cplusplus','}','#endif','#endif']
    return '\n'.join(kt)+'\n','\n'.join(header)+'\n'


def swift_bridge(contract):
    out=['// Generated by scripts/generate-core-bindings.py.','import Foundation','','enum CoreNativeWire {',
         '    private static func owned(_ pointer:UnsafeMutablePointer<CChar>?)->String {guard let pointer else{return ""};defer{st_ios_free(pointer)};return String(cString:pointer)}']
    for f in contract['bridge']:
        if f['c_return']!='string' or any(t!='string' for _,t in f['c_args']):continue
        names=[n for n,_ in f['c_args']]
        params=','.join(('_ ' if i==0 else '')+name+':String' for i,name in enumerate(names))
        body='owned('+f['c']+'('+','.join('p'+str(i) for i in range(len(names)))+'))'
        for i,name in reversed(list(enumerate(names))):body=name+'.withCString {p'+str(i)+' in '+body+'}'
        out += ['    static func '+f['kotlin']+'('+params+')->String {'+body+'}']
    return '\n'.join(out+['}'])+'\n'


def outputs(contract):
    for path in ('tunnel-core/src/session_api.rs','tunnel-core/src/drive/api.rs','tunnel-core/src/recovery_policy.rs'):
        match=re.search(r'pub const VERSION:\s*u16\s*=\s*(\d+)',(ROOT/path).read_text(encoding='utf-8'))
        if not match or int(match[1])!=contract['version']:raise ValueError('Update versioned binding metadata for '+path)
    all_models=models(contract);kt,h=bridge(contract)
    return {contract['kotlin_models']:kotlin(contract,all_models),contract['swift_models']:swift(contract,all_models),contract['kotlin_bridge']:kt,contract['c_header']:h,contract['swift_bridge']:swift_bridge(contract)}


def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--check',action='store_true');args=parser.parse_args()
    contract=json.loads(CONTRACT.read_text(encoding='utf-8'));failed=[]
    for path,body in outputs(contract).items():
        p=ROOT/path
        if args.check:
            if not p.exists() or p.read_text(encoding='utf-8')!=body:failed.append(path)
        else:p.parent.mkdir(parents=True,exist_ok=True);p.write_text(body,encoding='utf-8')
    if failed:print('Stale core bindings: '+', '.join(failed),file=sys.stderr);return 1
    print('PASS: core DTO codecs and native declarations '+('match Rust' if args.check else 'generated from Rust'))
    return 0

if __name__=='__main__':raise SystemExit(main())
