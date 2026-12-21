// Minimal host primitives for the embedded interpreter. Only psychoscript's
// guest standard library is visible to a program.
globalThis.performance = {now: () => Date.now()}
globalThis.crypto = {
  getRandomValues(array) {
    if (array.byteLength > 65536) throw RangeError("Too many random bytes")
    const bytes = new Uint8Array(array.buffer,array.byteOffset,array.byteLength)
    const hex = __random(bytes.length)
    for (let i=0;i<bytes.length;i++) bytes[i]=parseInt(hex.slice(2*i,2*i+2),16)
    return array
  },
  randomUUID() {
    const h=__random(16)
    return [h.slice(0,8),h.slice(8,12),"4"+h.slice(13,16),
      ((parseInt(h[16],16)&3)|8).toString(16)+h.slice(17,20),h.slice(20)].join("-")
  }
}
globalThis.TextEncoder = class {
  encode(s="") {
    const raw=unescape(encodeURIComponent(String(s).toWellFormed()))
    return Uint8Array.from(raw,c=>c.charCodeAt(0))
  }
  encodeInto(s,out) {
    let read=0,written=0
    for (const ch of s) {
      const bytes=this.encode(ch)
      if (written+bytes.length>out.byteLength) break
      out.set(bytes,written)
      read+=ch.length
      written+=bytes.length
    }
    return {read,written}
  }
}
globalThis.TextDecoder = class {
  constructor(label="utf-8",{fatal=false,ignoreBOM=false}={}) {
    if (!/^utf-?8$/i.test(label)) throw RangeError("Expected UTF-8")
    Object.assign(this,{encoding:"utf-8",fatal,ignoreBOM})
  }
  decode(input=new Uint8Array()) {
    const bytes=ArrayBuffer.isView(input)?new Uint8Array(input.buffer,input.byteOffset,input.byteLength):new Uint8Array(input)
    let text = ""
    const invalid=()=>{if(this.fatal) throw TypeError("Invalid UTF-8");return "\ufffd"}
    for (let i=0;i<bytes.length;) {
      const a=bytes[i++]
      if (a<128) {text+=String.fromCharCode(a); continue}
      let count=a>=194 && a<=223 ? 1 : a>=224 && a<=239 ? 2 : a>=240 && a<=244 ? 3 : 0
      let code=a & (127>>(count+1)), min=a===224?160:a===240?144:128, max=a===237?159:a===244?143:191
      if (!count) {text+=invalid(); continue}
      while (count && bytes[i]>=min && bytes[i]<=max) {
        code=(code<<6)|(bytes[i++]&63); count--; min=128; max=191
      }
      text+=count?invalid():String.fromCodePoint(code)
    }
    return !this.ignoreBOM && text.startsWith("\ufeff")?text.slice(1):text
  }
}
globalThis.AbortController = class {
  signal={aborted:false, listeners:new Set(),
    addEventListener(_,f){ this.listeners.add(f) },
    removeEventListener(_,f){ this.listeners.delete(f) }}
  abort(reason) {
    this.signal.aborted=true
    this.signal.reason=reason
    for(const f of this.signal.listeners) f()
    this.signal.listeners.clear()
  }
}

// Pair iterators are consumed by the interpreter both for guest objects and
// when encoding and restoring live URL/Headers bindings.
class Pairs {
  constructor(init=[]) {
    this.pairs=[]
    for(const pair of init[Symbol.iterator]?init:Object.entries(init)){
      if(pair.length!==2) throw TypeError("Expected a pair")
      this.append(String(pair[0]),String(pair[1]))
    }
  }
  key(k){return k}
  change(){}
  get size(){return this.pairs.length}
  get(k){return this.getAll(k)[0]??null}
  getAll(k){const name=this.key(k);return this.pairs.filter(([n])=>n===name).map(([,v])=>v)}
  has(k,v){return this.getAll(k).some(x=>v===undefined||v===x)}
  append(k,v){this.pairs.push([this.key(k),v]);this.change()}
  delete(k,v){
    const name=this.key(k)
    this.pairs=this.pairs.filter(([n,x])=>n!==name||(v!==undefined&&v!==x))
    this.change()
  }
  set(k,v){
    const name=this.key(k)
    const index=this.pairs.findIndex(([n])=>n===name)
    this.pairs=this.pairs.filter(([n])=>n!==name)
    this.pairs.splice(index<0?this.pairs.length:index,0,[name,v])
    this.change()
  }
  sort(){this.pairs.sort(([a],[b])=>a<b?-1:a>b?1:0);this.change()}
  entries(){return this.pairs.values()}
  [Symbol.iterator](){return this.entries()}
  *keys(){for(const [k] of this) yield k}
  *values(){for(const [,v] of this) yield v}
}
globalThis.Headers=class extends Pairs {
  key(k){
    if(!/^[!#$%&'*+.^_|~\x60a-z0-9-]+$/i.test(k))throw TypeError("Invalid header")
    return k.toLowerCase()
  }
  clean(v){if(/[\r\n\0]/.test(v))throw TypeError("Invalid header");return v.trim()}
  append(k,v){super.append(k,this.clean(v))}
  set(k,v){super.set(k,this.clean(v))}
  get(k){const values=this.getAll(k);return values.length?values.join(", "):null}
  getSetCookie(){return this.getAll("set-cookie")}
  *entries(){
    for(const k of [...new Set(this.pairs.map(([k])=>k))].sort()){
      if(k==="set-cookie") {for(const v of this.getAll(k)) yield [k,v]}
      else yield [k,this.get(k)]
    }
  }
}
globalThis.URLSearchParams=class extends Pairs {
  constructor(init=""){
    if(typeof init==="string"){
      const decode=s=>decodeURIComponent(s.replace(/\+/g," "))
      init=init.replace(/^\?/,"").split("&").filter(Boolean).map(pair=>{
        const i=pair.indexOf("=")
        return i<0?[decode(pair),""]:[decode(pair.slice(0,i)),decode(pair.slice(i+1))]
      })
    }
    super(init)
  }
  toString(){
    const encode=s=>encodeURIComponent(s.toWellFormed()).replace(/%20/g,"+").replace(/[!'()~]/g,c=>"%"+c.charCodeAt(0).toString(16).toUpperCase())
    return this.pairs.map(([k,v])=>encode(k)+"="+encode(v)).join("&")
  }
}
globalThis.URL=class {
  constructor(href,base){
    this.searchParams=new URLSearchParams()
    this.searchParams.change=()=>this.update(this.href,"","search",this.searchParams.toString())
    this.update(href,base??"","","")
  }
  update(href,base,key,value){
    const json=__url(JSON.stringify([href,base,key,value]))
    if(!json)throw TypeError("Invalid URL")
    this.data=JSON.parse(json)
    this.searchParams.pairs=new URLSearchParams(this.search).pairs
  }
}
for(const key of ["href","origin","protocol","username","password","hostname","host","port","pathname","search","hash"]){
  Object.defineProperty(URL.prototype,key,{
    get(){return this.data[key]},
    set(v){this.update(this.href,"",key,v)}
  })
}
const alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
globalThis.btoa=s=>{
  let acc=0,bits=0,result=""
  for(const c of s){
    if(c.charCodeAt(0)>255) throw TypeError("Expected bytes")
    acc=(acc<<8)|c.charCodeAt(0);bits+=8
    while(bits>=6){bits-=6;result+=alphabet[(acc>>>bits)&63]}
  }
  if(bits)result+=alphabet[(acc<<(6-bits))&63]
  return result.padEnd(Math.ceil(result.length/4)*4,"=")
}
globalThis.atob=s=>{
  let acc=0,bits=0,result=""
  s=s.replace(/[ \t\r\n\f]/g,"")
  if(s.length%4===0)s=s.replace(/={1,2}$/,"")
  if(s.length%4===1)throw TypeError("Invalid base64")
  for(const c of s){
    const i=alphabet.indexOf(c)
    if(i<0)throw TypeError("Invalid base64")
    acc=(acc<<6)|i;bits+=6
    if(bits>=8){bits-=8;result+=String.fromCharCode((acc>>>bits)&255)}
  }
  return result
}
