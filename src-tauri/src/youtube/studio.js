// Read only the displayed Studio labels, never login pages or account storage.
(() => {
  if (location.hostname !== "studio.youtube.com" || !location.pathname.startsWith("/TARGET/")) return null;
  const text = document.body.innerText;
  const lines = text.split(/\n|\t/).map(s => s.trim()).filter(Boolean);
  const value = label => {
    const i = lines.findIndex(line => label.test(line));
    if (i < 0) return null;
    const numeric = /^\d[\d.,\s]*(?:%|K|M|B|mil|mi)?$/i;
    return lines.slice(i+1, i+4).find(line => numeric.test(line)) || null;
  };
  if (location.pathname.includes("/comments")) {
    const rows = document.querySelectorAll("ytcp-comment-thread, ytcp-comment-thread-renderer, ytcp-comment-view-model");
    const comments = [];
    for (const row of rows) {
      const author = row.querySelector('#author-text, #author-name, a[href*="/@"]')?.innerText?.trim();
      const body = row.querySelector('#content-text, #comment-text, .comment-text')?.innerText?.trim();
      const link = row.querySelector('a[href*="watch?v="], a[href*="/video/"], a[href*="/shorts/"]')?.href;
      const video = link?.match(/(?:[?&]v=|\/(?:video|shorts)\/)([\w-]{11})/)?.[1];
      if (author && body) comments.push({author, text:body, video, at:""});
      if (comments.length === 20) break;
    }
    return comments.length ? {comments} : null;
  }
  const hours = value(/^(?:48 hour views|views · last 48 hours|visualizações nas últimas 48 horas)$/i);
  if (location.pathname.includes("tab-overview")) return hours ? {hours} : null;
  const impressions = value(/^(?:impressions|impressões)$/i);
  const ctr = value(/^(?:impressions click-through rate|click-through rate|taxa de cliques de impressões|taxa de cliques das impressões)$/i);
  const period = text.match(/(?:last|últimos)\s+(\d+)\s+(?:days|dias)/i)?.[1];
  return period && impressions && !impressions.includes("%") && ctr?.includes("%") ? {impressions, ctr, days:Number(period)} : null;
})()
