// Data only. The host rechecks every name and argument outside this realm.
(() => {
  const pending = new Map()
  let queue = [], seq = 0, done = false, value, failure, logs = []
  const send = (tool, args = {}) => new Promise((resolve, reject) => {
    const id = ++seq
    queue.push({id, tool, args})
    pending.set(id, {resolve, reject})
  })
  const print = (...items) => logs.push(items.map(x => typeof x === "string" ? x : JSON.stringify(x)).join(" "))
  const tools = Object.create(null)
  const remote = server => new Proxy(Object.create(null), {
    get: (_, name) => args => send("mcp", {server, method:"tools/call", name, arguments:args ?? {}})
  })
  const file = path => ({
    text: () => send("read", {path,format:"raw"}),
    json: () => send("read", {path,format:"json"}),
    exists: async () => { try { await send("read", {path,limit:1}); return true } catch { return false } }
  })
  class Glob {
    constructor(pattern) { this.pattern = pattern }
    async *scan(opts = {}) {
      let out = await send("glob", {pattern:this.pattern, path: typeof opts === "string" ? opts : opts.cwd})
      if (out !== "No matches") yield* out.split("\n")
    }
  }
  // Checkpoint plain values only. Never persist host functions, accessors or source code.
  const reserved = new Set([...Object.getOwnPropertyNames(globalThis), "__waja", "__wajaProgram",
    "sessionID","inputs","tools","search","print","console","Bun","fetch","__proto__"])
  const api = {
    restore(data) {
      for (const [name, value] of Object.entries(data)) {
        if (!reserved.has(name)) Object.defineProperty(globalThis, name,
          {value,writable:true,configurable:true,enumerable:true})
      }
    },
    snapshot() {
      const out = Object.create(null)
      for (const name of Object.keys(globalThis)) {
        if (reserved.has(name)) continue
        const v = Object.getOwnPropertyDescriptor(globalThis, name)?.value
        if (v === undefined || typeof v === "function") continue
        try {
          const text = JSON.stringify(v, (_, item) => {
            if (typeof item === "function" || typeof item === "undefined" || typeof item === "symbol"
              || (typeof item === "number" && !Number.isFinite(item))
              || (item && typeof item === "object" && !Array.isArray(item)
                && ![Object.prototype,null].includes(Object.getPrototypeOf(item)))) throw Error()
            return item
          })
          out[name] = JSON.parse(text)
        } catch { /* unsupported or cyclic value remains in the live interpreter */ }
      }
      return JSON.stringify(out)
    },
    init(id, catalog, servers, data) {
      queue = []; done = false; value = undefined; failure = undefined; logs = []; pending.clear()
      for (const k of Object.keys(tools)) delete tools[k]
      for (const item of catalog) {
        tools[item.name] = args => {
          const keys = item.parameters?.required ?? []
          if (typeof args === "string" && keys.length === 1) args = {[keys[0]]: args}
          return send(item.name, args)
        }
      }
      if (tools.terminal) tools.shell = args => tools.terminal(typeof args === "string" ? {command:args} : args)
      if (tools.mcp) for (const name of servers) {
        const ns = remote(name)
        if (!Object.hasOwn(tools, name)) tools[name] = ns
        if (!(name in tools.mcp)) tools.mcp[name] = ns
      }
      const search = async (opts = {}) => {
        const q = String(typeof opts === "string" ? opts : opts.query ?? "").toLowerCase()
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
        console:{log:print,info:print,warn:print,error:print},
        Bun:{file,write:(path,content)=>send("write",{path,content}),Glob},
        fetch: async (url, opts={}) => {
          const res=await send("fetch",{url,method:opts.method ?? "GET",body:opts.body,headers:opts.headers})
          return {...res,ok:res.status>=200 && res.status<300,text:async()=>res.body,json:async()=>JSON.parse(res.body)}
        }
      })
    },
    track(p, expression) {
      p.then(v => { value = expression ? v?.value : v; done = true },
             e => { failure=String(e); done = true })
    },
    settle(id, ok, result) {
      const promise = pending.get(id)
      if (!promise) throw new Error("Invalid pending tool")
      pending.delete(id)
      if (ok) promise.resolve(result)
      else promise.reject(new Error(result))
    },
    poll() {
      const requests = queue; queue = []
      return JSON.stringify({done,value,failure,logs,requests})
    }
  }
  Object.defineProperty(globalThis, "__waja", {value:Object.freeze(api)})
})()
