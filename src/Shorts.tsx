import { Check, X } from "lucide-react";
import { Dialog } from "radix-ui";
import { Fragment, useState } from "react";
import { type Choice, mmss } from "./api";
import { Button, Select } from "./ui";
import { tr } from "./i18n";

/** Which rounds become Shorts, and which of them go together in one. `rounds`: null while they are read. */
export function ShortsPicker({ rounds, problem, first = [], action, done, close }: { rounds: Choice[] | null; problem?: string; first?: number[][]; action: string; done: (groups: number[][]) => void; close: () => void }) {
  const [groups, setGroups] = useState(first);
  const all = rounds?.map((r) => r.id) ?? [], marked = groups.flat();
  /** Into Short `to`, a new one if there is none with that number; without `to`, out of them all. */
  const put = (id: number, to?: number) => {
    const next = groups.map((g) => g.filter((x) => x !== id));
    if (to !== undefined) (next[to] ??= []).push(id);
    setGroups(next.filter((g) => g.length));
  };
  const seconds = groups.map((g) => g.reduce((n, id) => n + (rounds?.find((r) => r.id === id)?.seconds ?? 0), 0));
  return (
    <Dialog.Root open onOpenChange={(v) => !v && close()}>
      <Dialog.Portal>
        <Dialog.Overlay className="scrim" />
        <Dialog.Content className="sheet" aria-describedby={undefined}>
          <header>
            <Dialog.Title>{tr("Rounds of the Shorts", "Rounds dos Shorts")}</Dialog.Title>
            <Dialog.Close asChild><Button look="plain" aria-label={tr("Close", "Fechar")} icon={<X size={17} />} /></Dialog.Close>
          </header>
          {!!all.length && (
            <div className="short-tools">
              <Button onClick={() => setGroups(marked.length < all.length ? [...groups, ...all.filter((id) => !marked.includes(id)).map((id) => [id])] : [])}>{marked.length < all.length ? tr("Select all", "Marcar todos") : tr("Unselect all", "Desmarcar todos")}</Button>
              <Button disabled={groups.length < 2} onClick={() => setGroups([marked])}>{tr("Join in one Short", "Juntar em um Short")}</Button>
              <Button disabled={groups.length === marked.length} onClick={() => setGroups(marked.map((id) => [id]))}>{tr("One Short for each round", "Um Short para cada round")}</Button>
            </div>
          )}
          <div className="short-rounds">
            {problem ? <p className="problem" role="alert">{problem}</p> : !rounds && <p className="note" role="status">{tr("Reading the match…", "Lendo a partida…")}</p>}
            {rounds?.map((r, n) => {
              const at = groups.findIndex((g) => g.includes(r.id));
              return (
                <Fragment key={r.id}>
                  {r.match !== rounds[n - 1]?.match && <h3 className="of-match">{r.map}{rounds[rounds.length - 1].match > 0 && <small>{tr(`Match ${r.match + 1}`, `Partida ${r.match + 1}`)}</small>}</h3>}
                  <div className="short-round">
                    <button type="button" className="moment" role="checkbox" aria-checked={at >= 0} onClick={() => put(r.id, at < 0 ? groups.length : undefined)}>
                      <span className="check" aria-hidden><Check size={12} strokeWidth={3.5} /></span>
                      <span className="round">Round {r.round}</span>
                      <span className="kills"><span>{r.kills.join(", ")}</span></span>
                      {r.badge && <span className="badge">{r.badge}</span>}
                      <span className="length">{mmss(r.seconds)}</span>
                    </button>
                    {at >= 0 && <Select label={tr(`Short of round ${r.round}`, `Short do round ${r.round}`)} value={`${at}`} set={(to) => put(r.id, Number(to))}
                      options={[...groups.map((_, i) => [`${i}`, `Short ${i + 1}`] as [string, string]), ...(groups[at].length > 1 ? [[`${groups.length}`, tr("New Short", "Novo Short")] as [string, string]] : [])]} />}
                  </div>
                </Fragment>
              );
            })}
          </div>
          <footer>
            <p className="note" role="status">{!marked.length ? tr("Mark the rounds. Each one becomes a Short, or choose the same Short for the ones that go together.", "Marque os rounds. Cada um vira um Short, ou escolha o mesmo Short para os que vão juntos.")
              : seconds.some((s) => s > 180) ? tr("One of them passes 3 minutes, and YouTube does not take it as a Short.", "Um deles passa de 3 minutos, e o YouTube não aceita como Short.")
              : `${groups.length} ${groups.length === 1 ? "Short" : "Shorts"}: ${seconds.map((s) => mmss(s)).join(" · ")}`}</p>
            <Button look="primary" disabled={!marked.length} onClick={() => { done(groups); close(); }}>{action}</Button>
          </footer>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
