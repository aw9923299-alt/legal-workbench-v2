import {useEffect} from 'react'
import {DatePicker,Modal} from 'antd'
import dayjs from 'dayjs'
import utc from 'dayjs/plugin/utc'
dayjs.extend(utc)

export const fmt=(ms:string|number)=>dayjs.utc(Number(ms)).utcOffset(480).format('YYYY-MM-DD HH:mm')
export const shanghai=(v:string)=>String(Date.parse(v+'+08:00'))
export function CalendarField({label,value,change,time=false}:{label:string,value:string,change:(s:string)=>void,time?:boolean}){
 const pattern=time?'YYYY-MM-DD HH:mm':'YYYY-MM-DD'
 const now=dayjs.utc().utcOffset(480)
 return <DatePicker className={time?'clock':'date'} aria-label={label} placeholder={label}
  format={pattern} value={value?dayjs.utc(value):null} showTime={time?{format:'HH:mm'}:false}
  defaultPickerValue={dayjs.utc(now.format(pattern))} showNow={false}
  onChange={d=>change(d?d.format(pattern).replace(' ','T'):'')}/>
}
const guards=new Set<symbol>()
export function useDirty(dirty:boolean){
 useEffect(()=>{
  if(!dirty)return
  const key=Symbol()
  guards.add(key)
  const unload=(e:BeforeUnloadEvent)=>{e.preventDefault();e.returnValue=true}
  window.addEventListener('beforeunload',unload)
  return ()=>{guards.delete(key);window.removeEventListener('beforeunload',unload)}
 },[dirty])
}
export function leave(action:()=>void,dirty=guards.size>0){
 if(!dirty){action();return}
 Modal.confirm({title:'放弃未保存的修改？',content:'离开后本次未保存的内容会丢失。',okText:'放弃并离开',cancelText:'继续编辑',onOk:action})
}
export function fatal(e:unknown){
 const k=String(e)
 if(/\b(denied|401|403)\b/i.test(k))return 'denied'
 if(k==='unavailable')return 'unavailable'
}
