// Keep all transport calls in the generated client. Secondary drawers must
// also clear the session on loss of access. Local errors stay with the form.
import {commands as generated} from './bindings'
import {fatal} from './Desktop'
export * from './bindings'

export const commands=new Proxy(generated,{
 get(target,key){
  const call=Reflect.get(target,key)
  if(typeof call!=='function')return call
  return async(...args:unknown[])=>{
   try{return await call(...args)}
   catch(e){
    const fault=fatal(e)
    if(fault)window.dispatchEvent(new CustomEvent('engine-disconnect',{detail:fault}))
    throw e
   }
  }
 }
})
