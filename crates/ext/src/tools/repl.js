// Runs *inside* the guest VM. The outer runtime rechecks every host call.
const require=undefined
const __wajaBind = (() => {
  const send = (tool, args = {}) => __dispatch(JSON.stringify({tool,args}))
  const sync = (tool, args) => __metadata(JSON.stringify({tool,args}))
  const print = (...items) => console.log(...items)
  const check = (opts,keys) => {
    for (const k of Object.keys(opts ?? {})) if (!keys.includes(k)) throw TypeError("Unsupported option: "+k)
  }
  const toBytes = data => {
    if (data instanceof Uint8Array) return data
    if (data instanceof ArrayBuffer) return new Uint8Array(data)
    if (typeof data !== "string") throw TypeError("Expected text, bytes or a file")
    return new TextEncoder().encode(data)
  }
  const decode = bytes => new TextDecoder().decode(bytes)
  const hex = Array.from({length:256},(_,i)=>i.toString(16).padStart(2,"0"))
  const encodeHex = bytes => {
    let s=""
    for(const b of bytes) s+=hex[b]
    return s
  }
  const fromHex = text => {
    const out=new Uint8Array(text.length/2)
    for(let j=0;j<out.length;j++) out[j]=parseInt(text.slice(j*2,j*2+2),16)
    return out
  }
  const mime = name => {
    const ext=name.split(".").pop().toLowerCase()
    if (/^(m|c)?[jt]sx?$/.test(ext)) return "text/javascript;charset=utf-8"
    if (/^(txt|log|ini)$/.test(ext)) return "text/plain;charset=utf-8"
    if (/^(woff2?|ttf|otf)$/.test(ext)) return "font/"+ext
    if (/^(png|gif|webp|avif|bmp)$/.test(ext)) return "image/"+ext
    return ({json:"application/json;charset=utf-8",map:"application/json;charset=utf-8",htm:"text/html;charset=utf-8",
      html:"text/html;charset=utf-8",css:"text/css;charset=utf-8",md:"text/markdown",csv:"text/csv",yaml:"text/yaml",
      yml:"text/yaml",toml:"application/toml",xml:"application/xml",pdf:"application/pdf",zip:"application/zip",
      gz:"application/gzip",wasm:"application/wasm",jpg:"image/jpeg",jpeg:"image/jpeg",svg:"image/svg+xml",
      ico:"image/x-icon",mp3:"audio/mpeg",wav:"audio/x-wav",mp4:"video/mp4",webm:"video/webm"})[ext] ?? "application/octet-stream"
  }
  const handles = new WeakMap()
  function pathOf(input) {
    if (handles.has(input)) return handles.get(input)
    if (typeof input !== "string") throw TypeError("Expected a file name")
    if (input.startsWith("file:///")) return decodeURIComponent(input.slice(7))
    return input
  }
  const put = async (path, data, options={}, operation="put") => {
    check(options,["createPath"])
    if (handles.has(data)) data=await data.bytes()
    else if (data && typeof data.arrayBuffer==="function") data=await data.arrayBuffer()
    const bytes=toBytes(data), binary=typeof data!=="string" || data.includes("\0")
    await send("write",{path:pathOf(path),content:binary?encodeHex(bytes):data,encoding:binary?"hex":"utf8",
      operation,createPath:options.createPath ?? true})
    return bytes.length
  }
  const writer=(path,opts={})=>{
    check(opts,["highWaterMark"])
    let chunks=[], length=0, started=false, chain=Promise.resolve()
    const flush=()=>{
      if (!length) return chain.then(()=>0)
      const bytes=new Uint8Array(length)
      let index=0
      for(const piece of chunks){bytes.set(piece,index); index+=piece.length}
      const action=started?"append":"put"
      chunks=[]; length=0; started=true
      return chain=chain.then(()=>put(path,bytes,{},action))
    }
    return {
      write(data) {
        const piece=toBytes(data).slice()
        chunks.push(piece); length+=piece.length
        if(length >= (opts.highWaterMark ?? Infinity)) return flush().then(()=>piece.length)
        return piece.length
      },
      flush,end:flush
    }
  }
  const file = (input,options={},range) => {
    check(options,["type"])
    const path=pathOf(input)
    const info=()=>sync("read",{path,format:"stat"})
    const bytes=async()=>{
      const all=fromHex(await send("read",{path,format:"bytes"}))
      return range ? all.slice(range.offset,range.offset+range.length) : all
    }
    const text=async()=>decode(await bytes())
    const remove=async()=>{await send("write",{path,content:"",operation:"delete"})}
    const f={
      name:path,type:options.type ?? mime(path),
      get size(){return range?.length ?? info()?.size ?? 0},
      get lastModified(){return info()?.mtimeMs ?? 0},
      text,bytes,arrayBuffer:async()=>(await bytes()).buffer,
      json:async()=>JSON.parse(await text()),
      exists:async()=>!!(await send("read",{path,format:"stat"})),
      async stat(){
        const m=await send("read",{path,format:"stat"})
        if(!m) throw Object.assign(Error("ENOENT"),{code:"ENOENT",path})
        return {...m,mtime:new Date(m.mtimeMs),isFile:()=>!m.directory,isDirectory:()=>m.directory,isSymbolicLink:()=>false}
      },
      slice(start,end,type){
        const size=f.size
        const bound=(v,d)=>typeof v!=="number"?d:Math.trunc(v<0?Math.max(size+v,0):Math.min(v,size))
        const a=bound(start,0),b=bound(end,size)
        return file(path,{type:[start,end,type].find(t=>typeof t==="string") ?? f.type},
          {offset:(range?.offset??0)+a,length:Math.max(0,b-a)})
      },
      write:data=>put(path,data),delete:remove,unlink:remove,writer:opts=>writer(path,opts)
    }
    handles.set(f,path)
    return f
  }
  class Glob {
    constructor(pattern) {
      if(typeof pattern!=="string" || pattern.length>2048) throw TypeError("Invalid glob")
      this.pattern=pattern
    }
    scan(opts){return this.scanSync(opts)}
    scanSync(opts={}) {
      if(typeof opts==="string") opts={cwd:opts}
      check(opts,["cwd","dot","absolute","onlyFiles"])
      const {cwd=".",dot=false,absolute=false,onlyFiles=true}=opts
      return sync("glob",{pattern:this.pattern,path:cwd,dot,absolute,onlyFiles,bun:true})
    }
    match(name){
      let re="^", braces=0
      for(let i=0;i<this.pattern.length;i++) {
        const c=this.pattern[i]
        if(c==="*" && this.pattern[i+1]==="*"){
          ++i
          if(this.pattern[i+1]==="/"){i++;re+="(?:.*/)?"}else re+=".*"
        }else if(c==="*")re+="[^/]*"
        else if(c==="?")re+="[^/]"
        else if(c==="{"){braces++;re+="(?:"}
        else if(c==="," && braces)re+="|"
        else if(c==="}" && braces){braces--;re+=")"}
        else if(c==="["){
          const end=this.pattern.indexOf("]",i+1)
          if(end<0)throw TypeError("Unclosed character class")
          re+="["+this.pattern.slice(i+1,end).replace(/^!/,"^")+"]"
          i=end
        }
        else re+=".+()[]{}|^$\\".includes(c)?"\\"+c:c
      }
      return new RegExp(re+"$").test(name)
    }
  }
  return ({id, catalog, servers, inputs:data}) => {
    const tools=Object.create(null)
    for (const item of catalog) {
      tools[item.name] = args => {
        const keys = item.parameters?.required ?? []
        if (typeof args === "string" && keys.length === 1) args = {[keys[0]]: args}
        return send(item.name, args)
      }
    }
    if (tools.terminal) tools.shell = args => tools.terminal(typeof args === "string" ? {command:args} : args)
    if (tools.mcp) for (const name of servers) {
      const ns = __mcp[name]
      if (!Object.hasOwn(tools, name)) tools[name] = ns
      if (!(name in tools.mcp)) tools.mcp[name] = ns
    }
    // The host only hears of a search, to show it. Whatever becomes of that, the search goes on.
    const tell = args => {
      try { return sync("search",args) } catch { return null }
    }
    const search = async (opts = {}) => {
      const query = String(typeof opts === "string" ? opts : opts.query ?? "")
      const id = tell({query,namespace:opts.namespace})
      let found
      try {
        found = await look(query.toLowerCase(),opts)
        return found
      } finally {
        if (id) tell({id,found:found?.map(t => t.name).join("\n").slice(0,8000)})
      }
    }
    const look = async (q, opts) => {
      const matches = t => JSON.stringify(t).toLowerCase().includes(q)
      if (!opts.namespace) return catalog.filter(matches)
      if (!servers.includes(opts.namespace)) return []
      const results = [], seen = new Set()
      let cursor
      do {
        const page = await send("mcp",{server:opts.namespace,method:"tools/list",cursor})
        results.push(...page.tools.filter(matches))
        cursor = page.nextCursor
        if (cursor && (typeof cursor !== "string" || seen.has(cursor) || seen.size >= 7))
          throw Error("Unexpected or excessive MCP catalog pagination")
        seen.add(cursor)
      } while (cursor)
      return results
    }
    Object.assign(globalThis, {sessionID:id,inputs:data,tools,search,print,
      Bun:{file,write:put,Glob},
      fetch: async (url, opts={}) => {
        const res=await send("fetch",{url,method:opts.method ?? "GET",body:handles.has(opts.body)?await opts.body.text():opts.body,headers:opts.headers})
        return {...res,ok:res.status>=200 && res.status<300,text:async()=>res.body,json:async()=>JSON.parse(res.body),bytes:async()=>toBytes(res.body),arrayBuffer:async()=>toBytes(res.body).buffer}
      }
    })
  }
})()
void 0
