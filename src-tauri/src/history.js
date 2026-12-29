// Runs in Steam's "personal game data" page, with the user signed in. Evaluated again and again: the first time on the
// right page it starts reading; each time it says how it is going, as JSON (WebView2 itself writes the dates as 1.7e+12). SITE, SINCE (ms) and "PT" come from history.rs.
JSON.stringify((() => {
  const tr = (en, pt) => ("PT" ? pt : en);
  const TABS = ["matchhistorypremier", "matchhistorycompetitivepermap"];
  if (location.origin !== SITE || /^\/login/.test(location.pathname)) return { state: "login" };
  if (document.readyState === "loading") return { state: "loading" };
  if (!/\/gcpd\/730/.test(location.pathname)) return { state: window.g_steamID ? "lost" : "login" };
  if (window.cs2hl) return window.cs2hl;

  const me = String(window.g_steamID || "");
  if (!/^7656\d{13}$/.test(me)) return { state: "login" };
  const base = 76561197960265728n;
  const home = location.pathname.replace(/\/gcpd\/.*/, "").toLowerCase(); // /id/name or /profiles/number
  const all = [];
  window.cs2hl = { state: "reading", count: 0 };

  const text = (e) => (e ? e.textContent.replace(/\s+/g, " ").trim() : "");
  const identity = (row) => {
    const low = row.querySelector("[data-miniprofile]")?.getAttribute("data-miniprofile");
    if (/^[1-9]\d{0,9}$/.test(low) && Number(low) <= 4294967295) return String(BigInt(low) + base);
    for (const link of row.querySelectorAll("a[href]")) {
      const url = new URL(link.getAttribute("href"), SITE);
      if (url.origin !== SITE) continue;
      const path = url.pathname.replace(/\/$/, "").toLowerCase();
      if (path === home) return me;
      const id = /^\/profiles\/(7656\d{13})$/.exec(path);
      if (id) return id[1];
    }
    return "";
  };

  const read = (match, tab) => {
    const about = [...match.querySelectorAll(".csgo_scoreboard_inner_left td")].map(text);
    const rows = [...match.querySelectorAll(".csgo_scoreboard_inner_right tr")];
    const date = about.map((t) => /(\d{4}-\d\d-\d\d) (\d\d:\d\d:\d\d)/.exec(t)).find(Boolean);
    const middle = rows.findIndex((r) => r.querySelector(".csgo_scoreboard_score"));
    const ids = rows.map(identity);
    const own = ids.indexOf(me);
    const score = /(\d+)\s*:\s*(\d+)/.exec(text(rows[middle]));
    if (!date || own < 0 || !score) return null;
    const heads = [...rows[0].querySelectorAll("th")].map(text);
    const n = (t) => parseInt(t.replace(/\D/g, ""), 10) || 0;
    const line = (row) => {
      const cells = [...row.querySelectorAll("td")].map(text);
      const cell = (name, at) => cells[heads.includes(name) ? heads.indexOf(name) : at] || "";
      const stars = cells[5] || "";
      return { kills: n(cell("K", 2)), assists: n(cell("A", 3)), deaths: n(cell("D", 4)), mvps: stars.includes("★") ? n(stars) || 1 : 0, hs: n(cell("HSP", 6)) };
    };
    const { mvps, ...numbers } = line(rows[own]);
    let players = []; // null: the scoreboard is odd, but my line is good
    // Steam page scripts may replace Array.entries with a list of elements, not pairs.
    for (let i = 0; i < rows.length; i++) {
      const row = rows[i];
      if (i === middle || row.querySelector("th")) continue;
      if (row.querySelectorAll("td").length < 7) {
        if (i === own) return null;
        players = null;
        break;
      }
      const { mvps: _, ...of } = line(row);
      players.push({ id: ids[i], name: text(row.querySelector(".playerNickname") || row.querySelector("td")), mine: (i < middle) === (own < middle), ...of });
    }
    if (players && !players.some((p) => !p.mine)) players = null;
    const time = about.map((t) => /Duration:\s*([\d:]+)/.exec(t)).find(Boolean);
    const points = [Number(score[1]), Number(score[2])];
    return {
      date: Date.parse(`${date[1]}T${date[2]}Z`), premier: tab === TABS[0], map: about[0].replace(/^(Competitive|Premier|Ranked)\s+/i, ""),
      score: own < middle ? points : points.reverse(),
      ...numbers, mvps, players,
      seconds: time ? time[1].split(":").reduce((t, p) => t * 60 + Number(p), 0) : 0,
    };
  };

  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const get = async (url) => {
    for (let i = 0; ; i++) {
      const r = await fetch(url, { credentials: "same-origin" }).catch(() => null);
      if (r && r.ok) return r;
      if (i === 4) throw new Error(r ? tr(`Steam answered ${r.status}. Wait a few minutes and try again.`, `A Steam respondeu ${r.status}. Espere alguns minutos e tente de novo.`) : tr("Could not reach Steam.", "Não consegui falar com a Steam."));
      await wait(3000 * (i + 1)); // it limits who asks too much
    }
  };

  (async () => {
    for (const tab of TABS) {
      const url = `${SITE}${home}/gcpd/730/?l=english&tab=${tab}`;
      let html = await (await get(url)).text();
      let token = (/g_sGcContinueToken\s*=\s*['"]([^'"]+)['"]/.exec(html) || [])[1];
      for (let page = 0; page < 500; page++) {
        const doc = new DOMParser().parseFromString(page ? `<table class="csgo_scoreboard_root">${html}</table>` : html, "text/html");
        const rows = [...doc.querySelectorAll(".csgo_scoreboard_inner_right")].map((t) => read(t.closest("table.csgo_scoreboard_root > tbody > tr") || t.parentElement.parentElement, tab));
        const found = rows.filter(Boolean); // one odd match must not hold the others
        const empty = !token && !doc.querySelector(".csgo_scoreboard_inner_left") &&
          (page ? !html.trim() : !!doc.querySelector("table.csgo_scoreboard_root") || /no (?:match history|matches (?:found|played))\b/i.test(text(doc.body)));
        if (doc.querySelector('form[action*="/login"], #loginForm, #error_box') || (!rows.length && !empty) || (rows.length > 1 && !found.length)) {
          throw new Error(tr("Could not read the match history. Check your Steam sign-in and try again.", "Não consegui ler o histórico de partidas. Confira se você está conectado à Steam e tente de novo."));
        }
        all.push(...found);
        window.cs2hl = { state: "reading", count: all.length };
        if (!token || !rows.length || found.some((m) => m.date <= SINCE)) break;
        await wait(350);
        const next = await (await get(`${url}&ajax=1&continue_token=${encodeURIComponent(token)}&sessionid=${encodeURIComponent(window.g_sessionID || "")}`)).json();
        if (!next.success) throw new Error(tr("Steam stopped the reading. Try again in a little while.", "A Steam interrompeu a leitura. Tente de novo daqui a pouco."));
        html = next.html || "";
        token = next.continue_token;
      }
    }
    window.cs2hl = { state: "done", player: me, matches: all };
  })().catch((e) => { window.cs2hl = { state: "failed", error: e.message }; });
  return window.cs2hl;
})())
