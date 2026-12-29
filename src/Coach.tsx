import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, CircleCheck, Crosshair, Target, X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useEffect, useState } from "react";
import { locale, tr } from "./i18n";
import { Button } from "./ui";
import "./report.css";

type Measure = { id: string; name: string; unit: string; mine: number | null; lobby: number | null; group: boolean | null };
type Cause = { id: string; count: number; more: boolean };
type Report = { recent: number; measures: Measure[]; causes: Cause[] };

const PRACTICE: Record<string, string> = {
  crosshair: tr("Before each corner, put the crosshair at head height, at the edge the enemy comes from.", "Antes de cada quina, deixe a mira na altura da cabeça, na beirada de onde o inimigo sai."),
  damage_time: tr("Look at one place at a time, and only show yourself ready to shoot.", "Olhe um lugar por vez e só apareça pronto para atirar."),
  accuracy: tr("Shoot short bursts and bring the crosshair back to the target between them.", "Atire em rajadas curtas e volte a mira para o alvo entre elas."),
  heads: tr("Start at head height, instead of climbing during the spray.", "Comece na altura da cabeça, em vez de subir durante o spray."),
  spray: tr("Before each session, practice the first ten bullets on a wall and then on moving targets.", "Antes de jogar, treine as dez primeiras balas na parede e depois em alvos móveis."),
  stopping: tr("Stop with the opposite key and only then fire the first bullet.", "Freie com a tecla contrária e só então dê o primeiro tiro."),
  openings: tr("Take the first duel after a flash, or with a teammate right behind you.", "Dispute o primeiro duelo depois de uma flash ou com um colega logo atrás."),
};
const DEATHS: Record<string, string> = {
  screen: tr("Clear one angle at a time.", "Confira um ângulo por vez ao avançar."),
  many: tr("Use cover to isolate one opponent.", "Use cobertura para enfrentar um inimigo por vez."),
  hands: tr("Draw your gun before peeking.", "Equipe a arma antes de se expor."),
  close: tr("Hold longer angles with a sniper.", "Com a sniper, segure ângulos mais longos."),
  blind: tr("Turn away from flashes.", "Vire de costas para as flashes."),
};

function show(m: { unit: string }, v: number) {
  const digits = m.unit === "°" ? 1 : 0;
  return v.toLocaleString(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits }) + (m.unit === "ms" ? " ms" : m.unit);
}

function Summary() {
  const [data, setData] = useState<Report>();
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    invoke<Report>("coach").then(v => live && setData(v), e => live && setError(String(e)));
    return () => { live = false; };
  }, []);
  if (error) return <p role="alert">{error}</p>;
  if (!data) return <p role="status">{tr("Analyzing matches…", "Analisando partidas…")}</p>;
  if (!data.recent) return <p>{tr("Open a match report first.", "Abra o painel de uma partida para começar.")}</p>;
  const cause = data.causes.find(c => c.more && DEATHS[c.id]);
  return <>
    <small>{tr("Recent matches analyzed", "Partidas recentes analisadas")} · {data.recent}</small>
    {[false, true].map(good => {
      const death = !good && cause;
      const items = data.measures.filter(m => m.group === good && m.mine != null && m.lobby != null).slice(0, death ? 2 : 3);
      return <section key={String(good)} className={good ? "keep" : "fix"}>
        <h3>{good ? <CircleCheck size={17} /> : <Target size={17} />}{good ? tr("Great", "Ótimo") : tr("Needs improvement", "Precisa melhorar")}</h3>
        {death && <article><strong>{DEATHS[death.id]}</strong><small>{tr("Related deaths", "Mortes nessa situação")} · {death.count}</small></article>}
        {items.map(m => <article key={m.id}>
          <strong>{m.name} · {show(m, m.mine!)}</strong> <small>{tr("Others", "Outros")} · {show(m, m.lobby!)}</small>
          {!good && <p>{PRACTICE[m.id]}</p>}
        </article>)}
        {!death && !items.length && <small>{good ? tr("No clear strength yet.", "Ainda sem destaque confirmado.") : tr("No clear weakness.", "Nenhum ponto fraco confirmado.")}</small>}
      </section>;
    })}
  </>;
}

export function Coach() {
  const title = tr("Analysis", "Análise");
  return <Dialog.Root>
    <Dialog.Trigger className="coach-card"><Crosshair size={22} /><span><strong>{title}</strong>
      <small>{tr("What to practice and what to keep doing", "O que treinar e o que manter")}</small></span><ChevronRight size={18} /></Dialog.Trigger>
    <Dialog.Portal>
      <Dialog.Overlay className="scrim" />
      <Dialog.Content className="sheet coach-summary" aria-describedby={undefined}>
        <header><Dialog.Title>{title}</Dialog.Title><Dialog.Close asChild><Button look="plain" aria-label={tr("Close", "Fechar")} icon={<X size={18} />} /></Dialog.Close></header>
        <Summary />
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
