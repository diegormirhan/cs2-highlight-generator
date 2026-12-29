import assert from "node:assert/strict";
import { test } from "node:test";

const ids = new Set();
for (const map of ["mirage","inferno","dust2","nuke","ancient","cache","anubis"]) {
  test(map, async () => {
    const { default: plays } = await import("../src/strategies/"+map+".ts");
    for (const side of ["T","CT"]) {
      const calls = plays.filter(p => p.side === side);
      for (const buy of ["pistol","anti","force","full"]) {
        const group = calls.filter(p => p.buy === buy);
        assert.ok(group.length >= 3, map+" "+side+" "+buy);
        for (const key of ["title","call","execution"]) {
          assert.equal(new Set(group.map(p => p[key])).size,group.length,key);
        }
      }
      assert.deepEqual(new Set(calls.map(p => p.buy)),new Set(["pistol","anti","force","full"]));
      if (side === "CT") assert.ok(calls.filter(p => p.aggressive).length >= 2);
    }
    for (const p of plays) {
      assert.ok(p.id && !ids.has(p.id), p.id);
      ids.add(p.id);
      assert.ok(!("roles" in p || "fallback" in p),p.id);
      if (map === "mirage") assert.doesNotMatch([p.title,p.call,p.execution].join(" "),/\b(conector|rampa|bilheteria)\b/i);
      for (const text of [p.title,p.call,p.execution,p.credit]) assert.ok(text.trim(),p.id);
      assert.equal(new URL(p.source).protocol,"https:");
    }
  });
}
