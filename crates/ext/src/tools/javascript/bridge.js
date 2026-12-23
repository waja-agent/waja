// Host side. A durable start only describes work. The Rust journal decides
// whether to deliver a receipt or dispatch a request through the tool gate.
globalThis.__waja = (() => {
  const {Runtime,Host} = Psychoscript
  let session, snapshot, result, failure, current, save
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
        // a search is only told, so that it can be shown
        if(!["read","glob","search"].includes(request.tool)) throw Error("Only metadata reads are synchronous")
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
  async function run(program) {
    const r=check(await program.run())
    if (r.ok!=="suspended") result={value:r.value,logs:r.logs ?? []}
  }

  // Reattach every suspended cell to the same heap. A durable host wait
  // merely registers its existing key. Rust dispatches only the current
  // cell's requests, and returns answers tagged with those exact keys.
  function restore(state,cell) {
    const restored=runtime.resume(state)
    session=restored.session
    let found=false
    for(const {runId,program} of restored.programs) {
      if(runId===current) {
        found=true
        run(program).catch(failed)
      } else if(cell.active.includes(runId)) {
        program.run().catch(failed)
      } else {
        // A cancelled job or a foreground client that has gone away.
        const controller=new AbortController()
        controller.abort()
        program.run({signal:controller.signal}).catch(()=>{})
      }
    }
    return found
  }
  async function start(cell,prelude) {
    current=cell.runId
    save=cell.snapshot
    result=failure=snapshot=undefined
    pending.clear()
    replies.clear()
    for (const [id,pair] of cell.answers ?? []) {
      if (!id.startsWith(current+":")) throw Error("Foreign host answer")
      replies.set(id,pair)
    }
    const state=cell.state && JSON.parse(cell.state)
    if(state?.header?.session?.suspended) {
      if(restore(state,cell)) return
    } else if(state) session=runtime.restore(state)
    if(cell.resuming) throw Error("The requested REPL continuation is missing")
    if(!session) {
      session=runtime.session()
      check(await session.eval(prelude))
      if(cell.baseline) check(await session.eval("Object.assign(globalThis,__data);void 0",{bindings:{__data:cell.baseline}}))
    }
    const {id,catalog,servers,inputs}=cell
    check(await session.eval("__wajaBind(__cell);void 0",{bindings:{__cell:{id,catalog,servers,inputs}}}))
    return run(session.program(cell.code,{runId:current,bindings:{inputs}}))
  }
  async function checkpoint(){
    if(failure) return
    if(replies.size) throw Error("Unmatched host answers")
    if(pending.size) {
      const paused=await session.suspend()
      snapshot=JSON.stringify(paused.state)
      session=undefined
    } else if(result && save) {
      snapshot=JSON.stringify(await session.save())
    }
  }
  return {
    init(cell,prelude) {start(cell,prelude).catch(failed)},
    checkpoint() {checkpoint().catch(failed)},
    state() {return snapshot ?? ""},
    poll() {
      const requests=Array.from(pending.values(),p=>p.request).filter(r=>r.id.startsWith(current+":"))
      return JSON.stringify({done:!!result,...result,failure,requests})
    }
  }
})()
