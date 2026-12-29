import { useEffect, useRef, useState } from "react";
import { Pencil, Plus, RotateCcw } from "lucide-react";
import { Button, Segmented, Switch, useNotify } from "./ui";
import { tr } from "./i18n";
import "./strategies.css";

const maps = { mirage:"Mirage", dust2:"Dust II", inferno:"Inferno", nuke:"Nuke", ancient:"Ancient", cache:"Cache", anubis:"Anubis" };
const packs = import.meta.glob<{default: Play[]}>("./strategies/*.ts", {eager:true});
const photos = import.meta.glob<string>("./maps/*.webp", {eager:true, import:"default"});
const buys = {pistol:"Pistol",anti:"Anti-eco",force:tr("Force buy","Forçado"),full:tr("Full buy","Armado")};
type Buy = keyof typeof buys;
const aggression = tr("Aggression","Agressão");
type TextFields = {title:string; call:string; execution:string};
const textOf = ({title,call,execution}:TextFields) => ({title,call,execution});
type Play = TextFields & {original?:TextFields; id:string; buy:Buy; aggressive?:boolean; side:string; source?:string; credit?:string};
const prefix = "strategy:";
const sideName = (s:string) => s === "T" ? tr("T","TR") : "CT";
const newTitle = tr("New strategy","Nova estratégia");

function personal(map:string) {
  const list:Play[] = [];
  for (const key of Object.keys(localStorage).sort()) {
    if (!key.startsWith(prefix+map+":")) continue;
    try {
      const item = JSON.parse(localStorage.getItem(key)!);
      if (!item || key !== prefix+map+":"+item.id || typeof item.call !== "string") continue;
      // Keep text from personal plays created before the single execution field.
      if (typeof item.execution !== "string") {
        item.execution = Array.isArray(item.roles) ? item.roles.filter(Boolean).join(" ") : "";
      }
      list.push(item);
    } catch { /* Skip only the damaged entry. */ }
  }
  return list;
}

export default function Strategies() {
  const [map, setMap] = useState(() => Object.keys(maps).find(m => m === localStorage.getItem("strategy-map")) ?? "mirage");
  return <div className="page tactics">
    <header className="page-head"><h1>{tr("Strategies","Estratégias")}</h1></header>
    <nav className="tac-maps">{Object.entries(maps).map(([id,name]) =>
      <button key={id} aria-pressed={map===id} style={{backgroundImage:'linear-gradient(#0002,#000c),url("'+photos["./maps/"+id+".webp"]+'")'}}
        onClick={() => {localStorage.setItem("strategy-map",id);setMap(id)}}>{name}</button>)}</nav>
    <Book key={map} map={map}/>
  </div>;
}

function Book({map}:{map:string}) {
  const notify = useNotify();
  const grid = useRef<HTMLDivElement>(null);
  function readCall() {
    requestAnimationFrame(() => {
      const el = grid.current;
      if (el && el.clientWidth <= 565) el.querySelector("article,form")?.scrollIntoView({block:"start"});
    });
  }
  const [mine, reload] = useState(() => personal(map));
  const last = prefix+"last:"+map;
  const [side, filter] = useState(() => localStorage.getItem(last)==="CT"?"CT":"T");
  const [buy, setBuy] = useState<Buy | "all">("all");
  const [push, setPush] = useState(false);
  const [selected, select] = useState(() => localStorage.getItem(last+":"+side) ?? "");
  const [draft, edit] = useState<Play>();
  const [remove, confirm] = useState(false);
  const order = Object.keys(buys);
  const catalog = [...(packs["./strategies/"+map+".ts"]?.default ?? [])]
    .sort((a,b)=>order.indexOf(a.buy)-order.indexOf(b.buy));
  const plays = [...mine.filter(p=>!p.source),...catalog.map(p=>{
    const saved = mine.find(item=>item.id===p.id);
    return saved ? {...p,...textOf(saved)} : p;
  })].filter(p=>side===p.side && (buy==="all" || buy===p.buy) && (!push || p.aggressive));
  const play = plays.find(p=>p.id===selected) ?? plays[0];
  useEffect(() => {
    const list = grid.current?.querySelector("aside");
    const button = list?.querySelector<HTMLElement>(".tac-choice[aria-pressed=true]");
    if (!list || !button) return;
    const top = button.getBoundingClientRect().top - list.getBoundingClientRect().top;
    if (top < 0 || top + button.offsetHeight > list.clientHeight) list.scrollTop += top;
  },[play?.id,buy,push,draft === undefined]);
  const noteKey = prefix+"note:"+play?.id;
  const [notes, refresh] = useState(() => localStorage.getItem(noteKey) ?? "");
  useEffect(() => {
    const sync = () => refresh(localStorage.getItem(noteKey) ?? "");
    sync();
    function changed(e: StorageEvent) {
      if (e.key === noteKey) sync();
      if (e.key?.startsWith(prefix+map+":")) reload(personal(map));
    }
    window.addEventListener("storage",changed);
    return () => window.removeEventListener("storage",changed);
  },[map,noteKey]);
  function write(key:string,value:string) {
    try {
      if (value) localStorage.setItem(key,value);
      else localStorage.removeItem(key);
      return true;
    } catch { notify({kind:"error",text:tr("Could not save locally","Falha ao salvar neste dispositivo")}); return false; }
  }
  function choose(id:string, team = side) {
    if (id) write(last+":"+team,id);
    select(id);
    edit(undefined);
    confirm(false);
  }
  function changeSide(team:string) {
    filter(team);
    write(last,team);
    setPush(false);
    choose(localStorage.getItem(last+":"+team) ?? "", team);
  }
  const sides:[string,string][] = [["T",sideName("T")],["CT","CT"]];
  const editLabel = tr("Edit","Editar");
  const restoreLabel = tr("Restore original text","Restaurar texto original");
  const original = play?.source ? catalog.find(p=>p.id===play.id) : play?.original;
  const edited = original && (play.title!==original.title || play.call!==original.call || play.execution!==original.execution);
  function restore() {
    if (!original) return;
    const value = play.source ? "" : JSON.stringify({...play,...textOf(original)});
    if (write(prefix+map+":"+play.id,value)) reload(personal(map));
  }
  const noteLabel = tr("My notes","Minhas anotações");
  return <>
    <div className="tac-filters">
      <Segmented label={tr("Side","Lado")} value={side} set={changeSide} options={sides}/>
      {(["all",...Object.keys(buys)] as (Buy | "all")[]).map(k=>
        <button key={k} aria-pressed={buy===k} onClick={()=>{setBuy(k);choose("")}}>{k==="all"?tr("All","Todas"):buys[k]}</button>)}
      {side==="CT" && <button aria-pressed={push} onClick={()=>{setPush(!push);choose("")}}>{aggression}</button>}
      <Button icon={<Plus size={16}/>} onClick={()=>{readCall();edit({id:crypto.randomUUID(),title:"",side,buy:buy==="all"?"full":buy,aggressive:push,call:"",execution:""})}}>{newTitle}</Button>
    </div>
    <div className="tac-grid" ref={grid}>
    <aside>
      {plays.map(p=><button className="tac-choice" key={p.id} aria-pressed={!draft && play.id===p.id} onClick={()=>{choose(p.id);readCall()}}>
        <b data-side={p.side}>{sideName(p.side)}</b><span>{p.title}<small>{buys[p.buy]}{p.aggressive && " · "+aggression}{!p.source && tr(" · Mine"," · Minha")}</small></span>
      </button>)}
      {!plays.length && <p>{tr("No calls with these filters.","Nenhuma call com esses filtros.")}</p>}
    </aside>
    {draft ? <form onSubmit={e=>{
      e.preventDefault();
      const saved = draft.source ? {id:draft.id,source:draft.source,...textOf(draft)}
        : {...draft,original:draft.original ?? textOf(mine.find(p=>p.id===draft.id) ?? draft)};
      if (!write(prefix+map+":"+draft.id,JSON.stringify(saved))) return;
      reload(personal(map));
      if (draft.side !== side) changeSide(draft.side);
      if (buy !== "all") setBuy(draft.buy);
      if (!draft.aggressive) setPush(false);
      choose(draft.id,draft.side);
    }}>
      <div className="tac-row"><h2>{draft.source || mine.some(p=>p.id===draft.id)?tr("Edit strategy","Editar estratégia"):newTitle}</h2>
        {!draft.source && <Segmented label={tr("Side","Lado")} options={sides} value={draft.side} set={side=>edit({...draft,side,aggressive:false})}/>}</div>
      {!draft.source && <div className="tac-filters">{(Object.keys(buys) as Buy[]).map(k=>
        <button key={k} aria-pressed={draft.buy===k} onClick={()=>edit({...draft,buy:k})} type="button">{buys[k]}</button>)}
        {draft.side==="CT" && <>{aggression}<Switch label={aggression} on={!!draft.aggressive} set={aggressive=>edit({...draft,aggressive})}/></>}
      </div>}
      <label>{tr("Name","Nome")}<input autoFocus required maxLength={80} value={draft.title} onChange={e=>edit({...draft,title:e.target.value})}/></label>
      <label>Call<textarea required maxLength={1500} value={draft.call} onChange={e=>edit({...draft,call:e.target.value})}/></label>
      <label>{tr("Execution","Execução")}<textarea maxLength={3000} placeholder={tr("Buy, routes, utility and timing","Compra, caminhos, granadas e hora de entrar")} value={draft.execution} onChange={e=>edit({...draft,execution:e.target.value})}/></label>
      <div className="tac-row"><Button onClick={()=>edit(undefined)}>{tr("Cancel","Cancelar")}</Button>
        <Button type="submit" look="primary" disabled={!draft.title.trim()||!draft.call.trim()}>{tr("Save","Salvar")}</Button></div>
    </form> : play && <article key={play.id}>
      <div className="tac-row tac-heading">
        <h2>{play.title}</h2><b data-side={play.side}>{sideName(play.side)}</b>
        <button title={editLabel} aria-label={editLabel} onClick={()=>edit(play)}><Pencil size={17}/></button>
        <button title={restoreLabel} aria-label={restoreLabel} disabled={!edited} onClick={restore}><RotateCcw size={17}/></button>
      </div>
      <p className="tac-call">{play.call}</p>
      {play.execution && <ul className="tac-execution">
        {play.execution.trim().split(/(?<=[.!?])\s+|\n+/).filter(Boolean).map((sentence,i)=><li key={i}>{sentence}</li>)}
      </ul>}
      <details className="tac-detail">
        <summary>{noteLabel}{notes && " •"}</summary>
        <label><textarea aria-label={noteLabel} maxLength={8000} value={notes} placeholder={tr("Saved automatically on this device","Salvo automaticamente neste dispositivo")} onChange={e=>{if(write(noteKey,e.target.value)) refresh(e.target.value)}}/></label>
      </details>
      {!play.source && <div className="tac-row">{remove ? <>
          <span>{tr("Delete strategy and notes?","Excluir estratégia e anotações?")}</span>
          <Button onClick={()=>confirm(false)}>{tr("Cancel","Cancelar")}</Button>
          <Button look="danger" onClick={()=>{if(write(prefix+map+":"+play.id,"")){write(noteKey,"");write(last+":"+side,"");reload(personal(map));choose("")}}}>{tr("Confirm","Confirmar")}</Button>
        </> : <Button look="danger" onClick={()=>confirm(true)}>{tr("Delete","Excluir")}</Button>}</div>}
    </article>}
  </div></>;
}
