// Host side. A durable start only describes work. The Rust journal decides
// whether to deliver a receipt or dispatch a request through the tool gate.
globalThis.__waja = (() => {
  const {Runtime,Host} = Psychoscript
  let session, program, snapshot, suspended, durable, result, failure
  const pending = new Map()
  function describe(payload,id) {
    const {tool,args} = JSON.parse(payload)
    if (typeof tool !== "string" || !args || typeof args !== "object") throw TypeError("Invalid request")
    return {id,tool,args}
  }
  const replies = new Map()
  function answer([ok,data]) {
    if(!ok) throw Error(data)
    return data
  }
  function dispatch(invoke) {
    return Host.durableFn({
      start(args,call) { return describe(invoke(...args),call.key) },
      wait(request) {
        if(replies.has(request.id)) {
          const reply=replies.get(request.id)
          replies.delete(request.id)
          return answer(reply)
        }
        return new Promise((resolve,reject) => pending.set(request.id,{request,resolve,reject}))
      },
      cancel(request) { pending.delete(request.id) }
    })
  }
  const runtime=Runtime.make({
    globalObject:{name:"globalThis"},
    globals:()=>({
      __dispatch:dispatch(s=>s),
      __metadata:Host.fn(([s])=>{
        const request=describe(s,null)
        if(!["read","glob"].includes(request.tool)) throw Error("Only metadata reads are synchronous")
        return answer(JSON.parse(__wajaSync(JSON.stringify(request))))
      }),
      __mcp:Host.namespace({
        keys:()=>[],
        resolve:([server,name,...rest])=>!name||rest.length ? Host.missing("Expected server and tool")
          : dispatch((args={})=>JSON.stringify({tool:"mcp",args:{server,method:"tools/call",name,arguments:args}}))
      })
    })
  }).experimental
  function check(r) {
    if(!r.ok) throw Error(r.error?.message ?? JSON.stringify(r.error ?? r))
    return r
  }
  function failed(error) {failure=String(error)}
  async function run() {
    const r=check(await program.run())
    if (r.ok==="suspended") return
    result={value:r.value,logs:r.logs ?? []}
    if(snapshot) {
      try { snapshot=JSON.stringify(await session.save()) }
      catch { snapshot="" }
    }
  }
  function resume(state) {
    ;({session,program}=runtime.resume(state))
    run().catch(failed)
  }
  async function start(cell,prelude) {
    durable=cell.durable
    snapshot=cell.snapshot
    result=failure=suspended=undefined
    if(cell.suspended) return resume(JSON.parse(cell.suspended))
    if(!session) {
      if(cell.state) session=runtime.restore(JSON.parse(cell.state))
      else {
        session=runtime.session()
        check(await session.eval(prelude))
        if(cell.baseline) check(await session.eval("Object.assign(globalThis,__data);void 0",{bindings:{__data:cell.baseline}}))
      }
    }
    const {id,catalog,servers,inputs}=cell
    check(await session.eval("__wajaBind(__cell);void 0",{bindings:{__cell:{id,catalog,servers,inputs}}}))
    program=session.program(cell.code)
    return run()
  }
  return {
    init(cell,prelude) {start(cell,prelude).catch(failed)},
    checkpoint() {
      if (durable && pending.size && !result && !failure)
        program.suspend().then(r=>{suspended=r.state}).catch(failed)
    },
    state() {return suspended ? JSON.stringify(suspended) : (snapshot || "")},
    settle(answers) {
      const calls=Array.from(pending.values())
      pending.clear()
      if(suspended) {
        calls.forEach(({request},i)=>replies.set(request.id,answers[i]))
        const state=suspended
        suspended=undefined
        resume(state)
      } else {
        calls.forEach(({resolve,reject},i)=>{
          const [ok,data]=answers[i]
          if(ok)resolve(data)
          else reject(Error(data))
        })
      }
    },
    poll() {
      return JSON.stringify({done:!!result,...result,failure,
        requests:Array.from(pending.values(),p=>p.request)})
    }
  }
})()
