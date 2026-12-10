// Parser spike: raw user messages that boon's Python tables drop, read with deadem
// (@deademx/deadlock 5.1.0). Shows guardian/objective kills with killer + position
// (BossKilled), kill bounty / first blood / scorer (HeroKilled), RejuvStatus event
// types, urn + rift team messages, and the victim_class -> entity class mapping.
//
// Usage:  npm install @deademx/deadlock   (in a folder with "type": "module")
//         node raw_messages.mjs path/to/match.dem
import { createReadStream } from 'node:fs';
import { InterceptorStage, Parser } from '@deademx/deadlock';
const path = process.argv[2];
const parser = new Parser();
const demo = parser.getDemo();
const samples = {};
const limits = { BossKilled: 80, RejuvStatus: 80, TeamMsg: 40, HudGameAnnouncement: 20, MidBossSpawned: 10, KillStreak: 12, HeroKilled: 8, GameOver: 2, BossDamaged: 6, PlayerRespawned: 3, AbilityNotify: 4, CurrencyChanged: 6, FlexSlotUnlocked: 6, ChatEvent: 10, SoulBagPickup: 4, EntityPortalled: 2 };
const classMap = new Map(); // victim_class -> Map(className -> count)
const attMap = new Map();
const cname = (h) => { try { const e = demo.getEntityByHandle(h); return e ? e.class.name : null; } catch { return 'ERR'; } };
const iname = (i) => { try { const e = demo.getEntity(i); return e ? e.class.name : null; } catch { return 'ERR'; } };
const bump = (m, k, n) => { if (!m.has(k)) m.set(k, new Map()); const mm = m.get(k); mm.set(n, (mm.get(n) || 0) + 1); };
parser.registerPreInterceptor(InterceptorStage.MESSAGE_PACKET, (dp, mp) => {
  const full = String(mp.type?.code ?? '');
  const name = full.replace(/^k_EUserMsg_/, '');
  if (name === 'Damage') {
    const d = mp.data;
    bump(classMap, d.victimClass, iname(d.entindexVictim));
    bump(attMap, d.attackerClass, iname(d.entindexAttacker));
    return;
  }
  if (!(name in limits)) return;
  (samples[name] ||= []);
  if (samples[name].length >= limits[name]) return;
  const d = mp.data; const extra = {};
  if (name === 'BossKilled') { extra.killedClass = cname(d.entityKilled); extra.killerClass = cname(d.entityKiller); }
  if (name === 'BossDamaged') { extra.cls = cname(d.entityDamaged); }
  if (name === 'RejuvStatus' || name === 'KillStreak' || name === 'PlayerRespawned') { extra.pawnClass = cname(d.playerPawn); }
  if (name === 'HeroKilled') { extra.victim = iname(d.entindexVictim); extra.attacker = iname(d.entindexAttacker); extra.inflictor = iname(d.entindexInflictor); }
  samples[name].push({ tick: dp.tick, data: d, extra });
});
const t = Date.now();
await parser.parse(createReadStream(path));
console.log('parsed in', ((Date.now() - t) / 1000).toFixed(1), 's');
const bi = (k, v) => typeof v === 'bigint' ? v.toString() : v;
console.log('== victim_class -> entity classes');
for (const [k, m] of [...classMap].sort((a, b) => a[0] - b[0])) console.log(' ', k, JSON.stringify([...m]));
console.log('== attacker_class -> entity classes');
for (const [k, m] of [...attMap].sort((a, b) => a[0] - b[0])) console.log(' ', k, JSON.stringify([...m]));
for (const [k, arr] of Object.entries(samples)) { console.log('--', k); for (const s of arr) console.log('  ', s.tick, JSON.stringify(s.data, bi), JSON.stringify(s.extra)); }
const gr = demo.getEntitiesByClassName('CCitadelGameRulesProxy')[0];
if (gr) { const f = gr.getFields ? gr.getFields() : null; console.log('== gamerules fields'); if (f) for (const [k, v] of (f instanceof Map ? f : Object.entries(f))) console.log('  ', k, '=', typeof v === 'object' ? JSON.stringify(v, bi) : String(v)); }
await parser.dispose();
