use super::{generated::{COMMITTED_MAP_SEED, World, WorldSource}, tests::start};
use crate::{
    data_source::DataSource,
    egress::{vitals::PlayerVitals, frame::{Client, Game}},
    item::{drop_spot, ground::{Loot, LootData}},
    live_handoff::LiveGame,
    monster::{ai::UnitId, live::{Area, PlayerSpec}},
    quest::Quests,
};
use std::sync::Arc;

fn open(expansion: bool) -> DataSource {
    let p = std::path::PathBuf::from(std::env::var_os("D2_SERVER_TEST_DATA").unwrap());
    DataSource::open_legacy(&p, expansion).unwrap()
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E3779B97F4A7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB);
    x ^ (x >> 31)
}

/// Run the normal population of a level and return the area with the unit of the SuperUnique row.
fn level_area(act: u8, level: i32, row: i16, difficulty: u8, expansion: bool, players: usize) -> (Area, UnitId, Vec<UnitId>) {
    let settings = LiveGame { difficulty, expansion, multiplayer: true };
    let mut a = open(expansion);
    let (source, stage) = match act {
        1 => WorldSource::generate_for_difficulty(&mut a, COMMITTED_MAP_SEED, difficulty),
        2 => WorldSource::generate_act2_for_difficulty(&mut a, COMMITTED_MAP_SEED, difficulty),
        _ => WorldSource::generate_act5_for_difficulty(&mut a, COMMITTED_MAP_SEED, difficulty),
    }
    .unwrap();
    let mut world = World::new(&source, stage, start(), settings).unwrap();
    let mut game = Game::default();
    let (rules, classes) = world.roster_rules().unwrap();
    let mut area = Area::with_map(rules, classes, &game, &[], &[], world.region(), world.map.take().unwrap());
    area.set_level_regions(world.level_regions());
    let (monstats, rows) = source.classes.spawn_tables().unwrap();
    area.set_monstats(monstats, rows);
    area.set_super_uniques(&a.read(r"data\global\excel\superuniques.bin").unwrap().unwrap().bytes);
    area.st.combat.rules = Some((*world.combat).clone());
    area.set_quests(Quests::new(7, true, difficulty));
    let mut ids = Vec::new();
    for i in 0..players {
        let client = Client { client_no: i as i32 + 1, guid: i as u32 + 1, class: 1, level: 90, party_id: 0xFFFF, room: Some(0), unit: Some(PlayerVitals { hitpoints: 4000 << 8, max_life: 4000 << 8, position: (1000, 1000), last_sent_hp_pct: 0x80, ..PlayerVitals::default() }), ..Client::default() };
        game.clients.push(client);
        let spec = PlayerSpec { client: i, strength: 100, dexterity: 100, armor_class: 10, tohit: 100, tohit_factor: 20, seed: (11 + i as u32, 666), vitality: 100, energy: 50, stats: &[] };
        ids.push(area.add_player(&game, &spec, &[]));
    }
    for room in 0..world.rooms.len() {
        if world.rooms[room].level == level {
            world.init_room_ex(area.map_mut(), room).unwrap();
        }
    }
    let spawns = world.init_new_rooms(area.map_mut()).unwrap();
    world.push_rooms(&mut area);
    for class in spawns.iter().filter_map(|s| s.class) {
        if let Some(rules) = world.rules_for_new_class(class).unwrap() {
            area.add_class_if_missing(rules);
        }
    }
    area.add_spawns(&game, &spawns, players);
    let traits = std::mem::take(&mut world.spawn_traits);
    area.apply_monster_traits(&traits);
    let class = match level { 25 => -1, 74 => 250, _ => 526 };
    let found = area.st.units.iter().find(|u| area.st.combat.monskill.boss_no.get(&u.id) == Some(&row)).or_else(|| area.st.units.iter().find(|u| u.class_id == class));
    let Some(found) = found else {
        let mut levels = BTreeMap::<i32, u32>::new();
        for r in &world.rooms { *levels.entry(r.level).or_default() += 1; }
        panic!("no boss row {row}: rooms by level {levels:?}, classes {:?}", area.st.units.iter().map(|u| u.class_id).collect::<std::collections::BTreeSet<_>>());
    };
    println!("level {level} boss row {row} boss_no {:?}", area.st.combat.monskill.boss_no.get(&found.id));
    let unit = found.id;
    (area, unit, ids)
}

#[derive(Default)]
struct Tally { kills: u32, with_key: u32, keys: [u32; 3], items: u64, max_items: usize, quality: std::collections::BTreeMap<i32, u32>, runes: u64 }

fn kill_many(area: &mut Area, data: &Arc<LootData>, victim: UnitId, killer: UnitId, n: u32, salt: u64) -> Tally {
    let mut t = Tally::default();
    for k in 0..n {
        if k % 500 == 0 {
            area.st.loot = Some(Loot::new(Arc::clone(data), mix(salt + u64::from(k)) as u32));
        }
        let u = &mut area.st.units[victim as usize];
        u.mode = crate::monster::ai::mode::NEUTRAL;
        u.seed = crate::seed::Seed::from_words(mix(salt ^ (u64::from(k) << 20)) as u32, 666);
        area.with_ctx(|ctx| ctx.kill_monster_by(victim, Some(killer), false));
        let loot = area.st.loot.as_mut().unwrap();
        let mut got = 0;
        t.items += loot.items.len() as u64;
        t.max_items = t.max_items.max(loot.items.len());
        for g in loot.items.drain(..) {
            drop_spot::unblock_item(&mut area.st.map, g.room.map(|r| r as usize), g.item.pos);
            let code = data.tables.item(g.item.class_id).unwrap().code().to_le_bytes();
            if code[0] == b'p' && code[1] == b'k' {
                t.keys[usize::from(code[2] - b'1')] += 1;
                *t.quality.entry(g.item.quality).or_default() += 1;
                got += 1;
            }
            if code[0] == b'r' && code[1].is_ascii_digit() {
                t.runes += 1;
            }
        }
        assert!(loot.unported.is_empty(), "{:?}", loot.unported);
        loot.unique_spawn.fill(0);
        area.st.events.clear();
        t.kills += 1;
        t.with_key += u32::from(got > 0);
    }
    t
}

fn print(label: &str, t: &Tally) {
    println!(
        "{label}: kills {} with_key {} keys(pk1,pk2,pk3) {:?} items/kill {:.3} max {} runes/kill {:.3} key_quality {:?}",
        t.kills, t.with_key, t.keys, t.items as f64 / f64::from(t.kills), t.max_items, t.runes as f64 / f64::from(t.kills), t.quality
    );
}

const BOSSES: [(&str, u8, i32, i16); 3] = [("countess", 1, 25, 6), ("summoner", 2, 74, 0), ("nihlathak", 5, 124, 0)];

fn boss_row(a: &mut DataSource, hc: i32) -> i16 {
    let bin = a.read(r"data\global\excel\superuniques.bin").unwrap().unwrap().bytes;
    let count = u32::from_le_bytes(bin[0..4].try_into().unwrap()) as usize;
    (0..count).find(|i| i32::from_le_bytes(bin[4 + i * 0x34 + 8..][..4].try_into().unwrap()) == hc).unwrap() as i16
}

#[test]
#[ignore = "temporary"]
fn zz_keys() {
    let data = Arc::new(LootData::load(&mut open(true)).unwrap());
    let rows = [6, 18, 60].map(|hc| boss_row(&mut open(true), hc));
    for (i, (name, act, level, _)) in BOSSES.iter().enumerate() {
        let row = rows[i];
        for diff in [2u8, 1, 0] {
            let (mut area, unit, p) = level_area(*act, *level, row, diff, true, 1);
            let n = if diff == 2 { 100_000 } else { 20_000 };
            let u = &area.st.units[unit as usize];
            println!("{name} d{diff}: class {} level {} type {:?} playercount {}", u.class_id, u.stat(12), area.st.combat.summon.mon_type.get(&unit), u.stat(100));
            print(&format!("{name} d{diff} p1"), &kill_many(&mut area, &data, unit, p[0], n, 1000 + i as u64 * 17 + u64::from(diff)));
            if diff != 2 {
                continue;
            }
            area.st.units[p[0] as usize].set(80, 1000);
            print(&format!("{name} d2 p1 mf1000"), &kill_many(&mut area, &data, unit, p[0], 40_000, 2000 + i as u64));
            area.st.units[p[0] as usize].set(80, 0);
            area.st.ladder = true;
            print(&format!("{name} d2 p1 ladder"), &kill_many(&mut area, &data, unit, p[0], 40_000, 3000 + i as u64));
            area.st.ladder = false;

            // Eight in the game when the boss spawns, alone or all partied next to it.
            let (mut area, unit, p) = level_area(*act, *level, row, diff, true, 8);
            println!("{name} 8p playercount {}", area.st.units[unit as usize].stat(100));
            let room = area.st.units[unit as usize].room;
            for &id in &p {
                area.st.units[id as usize].room = room;
            }
            print(&format!("{name} d2 p8 unpartied"), &kill_many(&mut area, &data, unit, p[0], 100_000, 4000 + i as u64));
            for &id in &p {
                area.st.combat.parties.insert(id, 1);
            }
            area.st.combat.party_lists.insert(1, p.clone().into_iter().collect());
            print(&format!("{name} d2 p8 partied"), &kill_many(&mut area, &data, unit, p[0], 100_000, 5000 + i as u64));
            // The boss spawned in a one-player game, seven joined later.
            area.st.units[unit as usize].set(100, 1);
            print(&format!("{name} d2 p8 boss-spawned-at-1"), &kill_many(&mut area, &data, unit, p[0], 100_000, 6000 + i as u64));
        }
    }
    // Countess's minions.
    let (mut area, boss, p) = level_area(1, 25, rows[0], 2, true, 1);
    let class = area.st.units[boss as usize].class_id;
    let minions: Vec<UnitId> = area.st.units.iter().filter(|u| u.class_id == class && u.id != boss && area.st.combat.summon.mon_type.get(&u.id).is_some_and(|t| t & 16 != 0)).map(|u| u.id).collect();
    println!("countess minions {}", minions.len());
    print("countess minion", &kill_many(&mut area, &data, minions[0], p[0], 40_000, 7000));
    // Classic.
    let classic = Arc::new(LootData::load(&mut open(false)).unwrap());
    for (i, (name, act, level, _)) in BOSSES.iter().take(2).enumerate() {
        let (mut area, unit, p) = level_area(*act, *level, rows[i], 2, false, 1);
        print(&format!("{name} classic d2 p1"), &kill_many(&mut area, &classic, unit, p[0], 20_000, 8000 + i as u64));
    }
}

use crate::item::{cube::{CubeHost, CubePlayer, LocalDate, SpecialOutput, StatRead, PAGE_CUBE}, generate::{self, GenContext, Item, mode, flag}, tables::ItemTables};
use crate::npc::{NpcTables, price, rolls, store};
use crate::seed::streams::{GameRng, HostClock};
use std::collections::BTreeMap;

fn item_code(t: &ItemTables, class: i32) -> String {
    String::from_utf8_lossy(&t.item(class).unwrap().code_bytes()).trim_end().to_string()
}
fn class_of(t: &ItemTables, code: &str) -> i32 {
    let mut c = [b' '; 4];
    c[..code.len()].copy_from_slice(code.as_bytes());
    t.class_from_code(u32::from_le_bytes(c)).unwrap()
}

#[test]
#[ignore = "temporary"]
fn zz_gamble() {
    let mut a = open(true);
    let data = Arc::new(LootData::load(&mut a).unwrap());
    let strings = a.load_strings().unwrap();
    let npc = NpcTables::load(&mut a, &data.tables, &strings).unwrap();
    let t = &data.tables;
    println!("gamble table {} weights {:?}", npc.gamble.len(), npc.gamble_weights);
    for (li, &plevel) in [1i32, 20, 50, 80, 99].iter().enumerate() {
        const WINDOWS: u32 = 20_000;
        let (mut rolled, mut fin) = (BTreeMap::<i32, u32>::new(), BTreeMap::<(i32, i32), u32>::new());
        let (mut eu, mut vu, mut el, mut vl, mut ou, mut ol) = (0f64, 0f64, 0f64, 0f64, 0u32, 0u32);
        let mut delta = BTreeMap::<i32, u32>::new();
        let mut bases = BTreeMap::<i32, u32>::new();
        let mut fail = BTreeMap::<String, u32>::new();
        let (mut n, mut slot_bad, mut short, mut price_diff) = (0u32, 0u32, 0u32, 0u32);
        let mut loot = Loot::new(Arc::clone(&data), 1);
        for w in 0..WINDOWS {
            let mut rng = GameRng::create(mix(u64::from(w) << 8 | li as u64) as u32 | 1, &mut HostClock);
            loot.unique_spawn.fill(0);
            let mut items: Vec<Item> = Vec::new();
            let mut slot = 0;
            let mut place = |_: &mut crate::seed::Seed, roll: rolls::GambleRoll| -> bool {
                // As LiveWorld::gamble_inventory does it.
                let ctx = store::template_context(roll.class, roll.quality, roll.level, true, 0, 147);
                let Some(mut item) = store::create_from_template(&mut loot, t, &ctx) else { return true };
                item.page = 0;
                store::repair_item(t, &mut item);
                item.flags &= !flag::IDENTIFIED;
                n += 1;
                *rolled.entry(roll.quality).or_default() += 1;
                *fin.entry((roll.quality, item.quality)).or_default() += 1;
                *delta.entry(roll.level - plevel).or_default() += 1;
                let code = item_code(t, item.class_id);
                if slot == 0 && code != "rin" || slot == 1 && code != "amu" {
                    slot_bad += 1;
                }
                // Which table entry this came from: its normal version.
                let norm = t.class_from_code(t.item(item.class_id).unwrap().norm_code()).unwrap_or(item.class_id);
                if slot >= 2 {
                    *bases.entry(norm).or_default() += 1;
                }
                slot += 1;
                let nr = t.item(norm).unwrap();
                let lvl = |c: u32| t.class_from_code(c).map(|k| i32::from(t.item(k).unwrap().level()));
                if let Some(ul) = lvl(nr.uber_code()).filter(|_| nr.uber_code() != nr.norm_code()) {
                    let pu = f64::from(((roll.level - ul) * npc.gamble_weights[0][3] + 1).max(0)) / 10000.0;
                    let pl = lvl(nr.ultra_code()).map_or(0.0, |l| if pu > 0.0 { (1.0 - pu) * f64::from(((roll.level - l) * npc.gamble_weights[0][4] + 1).max(0)) / 10000.0 } else { 0.0 });
                    eu += pu; vu += pu * (1.0 - pu); el += pl; vl += pl * (1.0 - pl);
                    let c = t.item(item.class_id).unwrap().code();
                    ou += u32::from(c == nr.uber_code());
                    ol += u32::from(c == nr.ultra_code());
                }
                if roll.quality != item.quality {
                    let dur = item.stat(crate::item::generate::stat::MAXDURABILITY);
                    let base = i32::from(t.item(item.class_id).unwrap().durability());
                    let mult = if base > 0 { format!("x{}", dur / base) } else { "none".into() };
                    *fail.entry(format!("{}->{} dur {mult}", roll.quality, item.quality)).or_default() += 1;
                }
                let p = price::gamble_price(t, plevel, &item);
                if p != original_price(t, plevel, item.class_id) {
                    price_diff += 1;
                }
                store::place_in_grid(t, &mut items, item, 0).is_ok()
            };
            rolls::gamble_inventory(rng.npc_control(), t, &npc, 0, true, plevel, &mut place);
            short += u32::from(slot < 14);
        }
        println!("== player level {plevel}: items {n} windows_short {short} slot12_wrong {slot_bad} price_mismatch {price_diff}");
        println!("rolled quality {rolled:?}\n(rolled,final) {fin:?}\nilvl-plvl {delta:?}");
        println!("exceptional exp {eu:.0} sd {:.1} obs {ou}; elite exp {el:.0} sd {:.1} obs {ol}", vu.sqrt(), vl.sqrt());
        println!("failed {fail:?}");
        // Offered bases against the table entries allowed at the highest item level possible.
        let top = ((plevel + 4).max(5)).min(99);
        let allowed: std::collections::BTreeSet<i32> = npc.gamble[..npc.gamble_limits[top as usize] as usize].iter().copied().collect();
        let outside = bases.keys().filter(|k| !allowed.contains(k)).count();
        println!("bases offered {} allowed {} outside {outside} min {:?} max {:?}", bases.len(), allowed.len(), bases.values().min(), bases.values().max());
        println!("ring price {} amulet price {}", price::gamble_price(t, plevel, &template(t, &data, "rin")), price::gamble_price(t, plevel, &template(t, &data, "amu")));
    }
}

fn template(t: &ItemTables, data: &Arc<LootData>, code: &str) -> Item {
    let mut loot = Loot::new(Arc::clone(data), 5);
    store::create_from_template(&mut loot, t, &store::template_context(class_of(t, code), 4, 50, true, 0, 147)).unwrap()
}

/// sCalcGamblePrice (D2Common/Items/Items.cpp:1231), written out from the original.
fn original_price(t: &ItemTables, level: i32, class: i32) -> i32 {
    let row = |c: u32| t.class_from_code(c).and_then(|k| t.item(k));
    let word = |r: &[u8], at: usize| i32::from_le_bytes(r[at..at + 4].try_into().unwrap());
    let norm = row(t.item(class).unwrap().norm_code()).unwrap();
    let code = String::from_utf8_lossy(&norm.code_bytes()).trim_end().to_string();
    if code == "rin" || code == "amu" {
        return word(&norm.0, 0xD4);
    }
    let count = ((norm.max_stack() + norm.min_stack()) / 2).max(1);
    let base = count * word(&norm.0, 0xE0);
    let tier = |c: u32, div: i32| match row(c) {
        Some(r) if c != 0 && c != 0x2020_2030 => ((100 * (level - i32::from(r.level())) / div + 1).max(0), word(&r.0, 0xE0)),
        _ => (0, 0),
    };
    let (uc, ucost) = tier(norm.uber_code(), 2);
    let (lc, lcost) = tier(norm.ultra_code(), 4);
    let nbase = (uc * ucost + lc * lcost + base * (10000 - lc - uc)) / 10000;
    let l = level.max(5);
    let il = i32::from(norm.level());
    ((2 * l + 1) / 3 + 20) * (nbase + 250 * (l + (il - 45).max(0) - il / 2) / 3) / 15
}

struct Host(i32);
impl CubeHost for Host {
    fn local_date(&mut self) -> LocalDate { LocalDate { day: 15, day_of_week: 3 } }
    fn player_stat(&mut self, _r: StatRead, stat: i32) -> i32 { if stat == 12 { self.0 } else { 0 } }
    fn special_output(&mut self, _o: SpecialOutput) -> bool { false }
}

fn make(loot: &mut Loot, data: &Arc<LootData>, code: &str, quality: i32, ilvl: i32, k: usize) -> Item {
    let t = &data.tables;
    let ctx = GenContext { class_id: class_of(t, code), quality, file_index: 0, flags: 0x10, item_level: ilvl, pos: (0, 0), item_format: 0x65, expansion: true, difficulty: 2, closed_non_ladder: false, source_class: Some(1), source_is_player: true };
    let mut item = generate::create_item_instance(t, &mut loot.rng, &ctx).expect(code);
    item.mode = mode::CONTAINER;
    item.page = PAGE_CUBE;
    item.pos = ((k % 3) as i32, (k / 3) as i32);
    item
}

/// Put `inputs` (code, quality) in the cube and press transmute. The first item sets the item level.
fn cube(loot: &mut Loot, data: &Arc<LootData>, inputs: &[(&str, i32)], plvl: i32, ilvl: i32) -> (Option<usize>, Vec<Item>) {
    let items: Vec<Item> = inputs.iter().enumerate().map(|(k, &(c, q))| make(loot, data, c, q, ilvl, k)).collect();
    let inv = loot.inventory(0);
    inv.items = items;
    inv.class_id = Some(1);
    inv.expansion = true;
    inv.player_guid = 1;
    let player = CubePlayer { guid: 1, class_id: 1, level: plvl, difficulty: 2, expansion: true, item_format: 0x65, ladder_excluded: false };
    let result = loot.transmute(0, &player, &mut Host(plvl));
    let inv = loot.inventory(0);
    let out = inv.items.iter().filter(|i| result.outputs.contains(&i.guid)).cloned().collect();
    inv.items.clear();
    inv.direct.clear();
    (result.recipe, out)
}

#[test]
#[ignore = "temporary"]
fn zz_craft() {
    let data = Arc::new(LootData::load(&mut open(true)).unwrap());
    let t = &data.tables;
    let crafts: Vec<usize> = (0..data.cube_recipes.len()).filter(|&i| data.cube_recipes[i].outputs[0].quality == 8).collect();
    println!("craft recipes {} rows {:?}..{:?} total recipes {}", crafts.len(), crafts.first(), crafts.last(), data.cube_recipes.len());
    let representative = |ty: &str| match ty { "amul" => "amu", "ring" => "rin", "blun" => "mac", "axe" => "hax", "rod" => "wnd", "spea" => "spr", other => panic!("type {other}") };
    let mut counts = BTreeMap::<i32, BTreeMap<usize, u32>>::new();
    let mut loot = Loot::new(Arc::clone(&data), 99);
    let (mut bad, mut checked, mut refused_ok, mut refused_bad) = (Vec::new(), 0u32, 0u32, Vec::new());
    for &ri in &crafts {
        let r = data.cube_recipes[ri].clone();
        let codes: Vec<String> = r.inputs.iter().filter(|i| i.flags != 0).map(|i| {
            if i.flags & 2 != 0 {
                let ty = String::from_utf8_lossy(&t.item_type_row(i32::from(i.class)).unwrap().code()).trim_end().to_string();
                representative(&ty).to_string()
            } else {
                item_code(t, i32::from(i.class))
            }
        }).collect();
        let base = codes[0].clone();
        let good: Vec<(&str, i32)> = vec![(&codes[0], 4), (&codes[1], 4), (&codes[2], 2), (&codes[3], 2)];
        // Upgraded versions of the base the recipe must also take.
        let mut bases = vec![base.clone()];
        if r.inputs[0].flags & 0x80 != 0 {
            let row = t.item(class_of(t, &base)).unwrap();
            for c in [row.uber_code(), row.ultra_code()] {
                bases.push(item_code(t, t.class_from_code(c).unwrap()));
            }
        }
        // (player level, item level) giving 30, 31, 50, 51, 70, 71, 99 and 1.
        for (plvl, ilvl) in [(1, 1), (30, 30), (32, 30), (50, 51), (52, 50), (70, 71), (72, 70), (99, 99)] {
            let want_ilvl = (plvl / 2 + ilvl / 2).max(1);
            let mut mods = BTreeMap::<(u32, u32), (i32, i32, u32)>::new();
            let trials = 400;
            for n in 0..trials {
                let b = &bases[n % bases.len()];
                let mut inputs = good.clone();
                inputs[0] = (b, 4);
                let (hit, out) = cube(&mut loot, &data, &inputs, plvl, ilvl);
                checked += 1;
                let Some(o) = out.first() else { bad.push(format!("{ri} no output ({hit:?}) base {b}")); continue };
                if hit != Some(ri) || out.len() != 1 || o.quality != 8 || item_code(t, o.class_id) != *b || o.item_level != want_ilvl {
                    bad.push(format!("{ri} hit {hit:?} n {} q {} code {} ilvl {} want {want_ilvl} base {b}", out.len(), o.quality, item_code(t, o.class_id), o.item_level));
                    continue;
                }
                let count = o.prefixes.iter().chain(o.suffixes.iter()).filter(|&&a| a != 0).count();
                *counts.entry(want_ilvl).or_default().entry(count).or_default() += 1;
                if ilvl == 99 {
                    for l in o.mods.iter().filter(|l| l.state != 0) {
                        for &(k, v) in &l.stats {
                            let e = mods.entry((l.state as u32, k)).or_insert((v, v, 0));
                            e.0 = e.0.min(v);
                            e.1 = e.1.max(v);
                            e.2 += 1;
                        }
                    }
                }
            }
            if ilvl == 99 {
                let fixed: Vec<String> = mods.iter().map(|(&(s, k), &(lo, hi, n))| format!("s{s} stat{}/{}:{lo}..{hi} ({n})", k >> 16, k & 0xFFFF)).collect();
                let want: Vec<(i32, u16, i16, i16)> = r.outputs[0].mods.iter().filter(|m| m.code >= 0).map(|m| (m.code, m.param as u16, m.min as i16, m.max as i16)).collect();
                println!("recipe {ri} {base}: table mods {want:?}\n    got {fixed:?}");
            }
        }
        // Refusals: each change must leave the recipe unused.
        let rune: u32 = codes[2][1..].parse().unwrap();
        let wrong_rune = format!("r{:02}", rune + 1);
        let flawless = format!("gl{}", &codes[3][2..]);
        let other_gem = if codes[3] == "gpr" { "gpb".to_string() } else { "gpr".to_string() };
        let mut cases: Vec<(&str, Vec<(&str, i32)>)> = Vec::new();
        for (name, at, item) in [("wrong rune", 2, (wrong_rune.as_str(), 2)), ("flawless gem", 3, (flawless.as_str(), 2)), ("other gem", 3, (other_gem.as_str(), 2)),
            ("normal base", 0, (codes[0].as_str(), 2)), ("superior base", 0, (codes[0].as_str(), 3)), ("rare base", 0, (codes[0].as_str(), 6)), ("other base", 0, (if base == "cap" { "skp" } else { "cap" }, 4))] {
            let mut c = good.clone();
            c[at] = item;
            cases.push((name, c));
        }
        cases.push(("no jewel", vec![good[0], good[2], good[3]]));
        let mut extra = good.clone();
        extra.push(("jew", 4));
        cases.push(("extra jewel", extra));
        for (name, inputs) in cases {
            // A ring or amulet cannot be normal; skip what cannot exist.
            if (base == "rin" || base == "amu") && name.ends_with("base") && name != "other base" && name != "rare base" {
                continue;
            }
            let (hit, out) = cube(&mut loot, &data, &inputs, 90, 90);
            if hit == Some(ri) || out.iter().any(|o| o.quality == 8) {
                refused_bad.push(format!("{ri} {name}: hit {hit:?}"));
            } else {
                refused_ok += 1;
            }
        }
    }
    println!("crafted {checked} bad {} {:?}", bad.len(), &bad[..bad.len().min(20)]);
    println!("refusals ok {refused_ok} bad {} {:?}", refused_bad.len(), &refused_bad[..refused_bad.len().min(20)]);
    println!("affix counts by item level {counts:?}");
}

#[test]
#[ignore = "temporary"]
fn zz_craft_mods() {
    let data = Arc::new(LootData::load(&mut open(true)).unwrap());
    let mut bare = LootData::load(&mut open(true)).unwrap();
    for r in bare.cube_recipes.iter_mut().filter(|r| r.outputs[0].quality == 8) {
        for m in r.outputs[0].mods.iter_mut() { m.code = -1; }
    }
    let bare = Arc::new(bare);
    let t = &data.tables;
    let rep = |ty: &str| match ty { "amul" => "amu", "ring" => "rin", "blun" => "mac", "axe" => "hax", "rod" => "wnd", "spea" => "spr", o => panic!("{o}") };
    let flat = |i: &Item| {
        let mut m = BTreeMap::<u32, i64>::new();
        for (&k, &v) in i.stats.iter() { *m.entry(k).or_default() += i64::from(v); }
        for l in &i.mods { for &(k, v) in &l.stats { *m.entry(k).or_default() += i64::from(v); } }
        m
    };
    for ri in (0..data.cube_recipes.len()).filter(|&i| data.cube_recipes[i].outputs[0].quality == 8) {
        let codes: Vec<String> = data.cube_recipes[ri].inputs.iter().filter(|i| i.flags != 0).map(|i| if i.flags & 2 != 0 {
            rep(String::from_utf8_lossy(&t.item_type_row(i32::from(i.class)).unwrap().code()).trim_end()).to_string()
        } else { item_code(t, i32::from(i.class)) }).collect();
        let inputs = [(codes[0].as_str(), 4), (codes[1].as_str(), 4), (codes[2].as_str(), 2), (codes[3].as_str(), 2)];
        let mut diff = BTreeMap::<u32, (i64, i64, u32)>::new();
        for n in 0..2000u32 {
            let seed = mix(u64::from(n) << 16 | ri as u64) as u32 | 1;
            let (_, a) = cube(&mut Loot::new(Arc::clone(&data), seed), &data, &inputs, 90, 90);
            let (_, b) = cube(&mut Loot::new(Arc::clone(&bare), seed), &bare, &inputs, 90, 90);
            let (a, b) = (&a[0], &b[0]);
            assert_eq!((a.prefixes, a.suffixes), (b.prefixes, b.suffixes));
            let (fa, fb) = (flat(a), flat(b));
            for (&k, &v) in &fa {
                let d = v - fb.get(&k).copied().unwrap_or(0);
                if d != 0 {
                    let e = diff.entry(k).or_insert((d, d, 0));
                    e.0 = e.0.min(d); e.1 = e.1.max(d); e.2 += 1;
                }
            }
        }
        println!("{ri} {} {:?}", codes[0], diff.iter().map(|(&k, &(lo, hi, n))| format!("{}/{}:{lo}..{hi}x{n}", k >> 16, k & 0xFFFF)).collect::<Vec<_>>());
    }
}
