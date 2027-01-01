"""Executable, sequential specification of Settlement Sim. See SPEC.md."""
from collections import deque
from copy import deepcopy
from pathlib import Path

SPEC = Path(__file__).with_name("SPEC.md").read_text()


def rows(name):
    fence = chr(96) * 3
    body = SPEC.split(fence + name + "\n")[1].split(fence)[0]
    return [line.split() for line in body.splitlines()]


def names(table):
    return [r[0] for r in rows(table)]


def integers(strings):
    return list(map(int, strings))


def bundles(text):
    if text == "-":
        return {}
    return {part.split(":")[0]: int(part.split(":")[1]) for part in text.split(",")}


GOODS = names("goods")
BUILDINGS = names("buildings")
TECH = names("technologies")
POLICY = names("policies")
UNITS = names("units")
GROUND = "plain forest hill coast marsh basalt".split()
WEATHER = "mild rain dry storm frost fog".split()
ITEM = {k: integers(fields) for k, *fields in rows("goods")}
PLAN = {r[0]: (r[1], *integers(r[2:9]), r[9], bundles(r[10]), bundles(r[11]))
        for r in rows("buildings")}
STUDY = {r[0]: (int(r[1]), int(r[2]), r[3], r[4], int(r[5]), int(r[6]))
         for r in rows("technologies")}
BONUS = {k: integers(fields) for k, *fields in rows("policies")}
PROFILE = {k: integers(fields) for k, *fields in rows("units")}
START = {
    13: ("farm", 0), 15: ("well", 0), 16: ("mill", 0), 17: ("oven", 0),
    19: ("camp", 1), 20: ("pit", 2), 23: ("pier", 3), 37: ("garden", 1),
    39: ("depot", 0), 40: ("school", 0), 41: ("market", 0),
    43: ("house", 0), 44: ("house", 0), 46: ("house", 0), 49: ("house", 0),
    53: ("house", 0), 55: ("farm", 0), 56: ("well", 4), 59: ("pier", 3)
}
PASSIVE = {"empty", "road", "hall", "house", "depot", "park"}
CORE = {"empty", "road", "hall"}
UPGRADES = "house oven mill farm pier well camp pit school market depot".split()
DRAW_ORDER = "farm well mill oven pier camp pit house school market depot garden".split()
SYMBOLS = ".@+HFWMOCLQNKISGATXDVRUPZBYJEnlg"
assert len(SYMBOLS) == len(BUILDINGS)


def bounded(x):
    return max(0, min(100, x))


def add(h, x):
    return (h * 65599 + x) % 1000000007


def digest(seq):
    h = 17
    for x in seq:
        h = add(h, x)
    return h


def numbers(seq):
    return ",".join(map(str, seq)) or "-"


def neighbors(i, width=12, height=12):
    x, y = i % width, i // width
    return ([i - width] if y else []) + ([i - 1] if x else []) + (
        [i + 1] if x + 1 < width else []) + ([i + width] if y + 1 < height else [])


def distance(a, b, width=12):
    return abs(a % width - b % width) + abs(a // width - b // width)


class Stream:
    def __init__(self, seed):
        self.state = seed

    def draw(self):
        self.state = (self.state * 48271 + 11) % 2147483647
        return self.state


# Combat

class Fighter:
    def __init__(self, index, kind, pos, strength):
        self.id = index
        self.side = index // 4
        self.kind = kind
        self.pos = pos
        hp, atk, armor, reach, moves, speed, weak = PROFILE[kind]
        self.hp = self.full = hp + strength
        self.attack = atk + strength // 4
        self.armor = armor
        self.reach = reach
        self.moves = moves
        self.speed = speed
        self.weak = weak
        self.poison = 0
        self.stun = False


class Battle:
    def __init__(self, key, strength):
        self.rng = Stream(key + 73)
        self.units = []
        self.ground = []
        self.log = 17
        self.rounds = self.damage = self.healing = self.steps = 0
        for i in range(48):
            roll = self.rng.draw() % 12
            # 0 open, 1 cover, 2 bog, 3 rock
            self.ground.append(0 if i % 8 in (0, 7) else
                               3 if roll == 0 else 2 if roll < 3 else 1 if roll < 6 else 0)
        for i in range(8):
            roll = self.rng.draw()
            level = strength if i < 4 else key % 9
            kind = UNITS[(roll % 6) + (0 if i < 4 else 6)]
            self.units.append(Fighter(i, kind, (i % 4 + 1) * 8 + (i // 4) * 7, level))

    def record(self, *values):
        for v in values:
            self.log = add(self.log, v)

    def living(self, side):
        return [u for u in self.units if u.side == side and u.hp > 0]

    def visible(self, pos, other):
        if pos // 8 == other // 8:
            stride = 1
        elif pos % 8 == other % 8:
            stride = 8
        else:
            return True
        return all(self.ground[i] != 3 for i in range(min(pos, other) + stride,
                                                        max(pos, other), stride))

    def target(self, actor, pos):
        enemies = self.living(1 - actor.side)
        can_hit = [u for u in enemies if distance(pos, u.pos, 8) <= actor.reach
                   and self.visible(pos, u.pos)]
        return min(can_hit, key=lambda u: (u.hp if actor.weak else 0,
                                          distance(pos, u.pos, 8), u.id), default=None)

    def advance(self, u):
        # The path excludes the origin and includes the firing position.
        busy = {v.pos for v in self.units if v.hp > 0}
        q = deque([(u.pos, [])])
        while q:
            at, path = q.popleft()
            if self.target(u, at):
                for cell in path[:u.moves]:
                    self.record(1, u.id, cell)
                    self.steps += 1
                    u.pos = cell
                    if self.ground[cell] == 2 and u.kind not in ("scout", "wolf"):
                        break
                return
            for cell in neighbors(at, 8, 6):
                if cell not in busy and self.ground[cell] != 3:
                    busy.add(cell)
                    q.append((cell, path + [cell]))

    def heal(self, u, target, amount):
        restored = min(amount, target.full - target.hp)
        target.hp += restored
        self.healing += restored
        self.record(2, u.id, target.id, restored)

    def wound(self, target, amount):
        loss = min(amount, target.hp)
        self.damage += loss
        target.hp -= loss
        self.record(3, target.id, loss)

    def take_turn(self, u):
        if u.poison:
            self.wound(u, 2)
            u.poison -= 1
            if not u.hp:
                return
        if u.kind == "brute" and u.hp < u.full:
            self.heal(u, u, 1)
        if u.stun:
            u.stun = False
            self.record(4, u.id)
            return
        if u.kind == "medic":
            patients = [v for v in self.living(u.side) if v.hp < v.full
                        and distance(u.pos, v.pos, 8) <= 2]
            if patients:
                patient = min(patients, key=lambda v: (v.hp - v.full, v.id))
                patient.poison = 0
                self.heal(u, patient, 6)
                return
        target = self.target(u, u.pos)
        moved = target is None
        if moved:
            self.advance(u)
            target = self.target(u, u.pos)
        if target is None:
            return
        roll = self.rng.draw()
        power = u.attack + roll % 3
        if u.kind == "knight" and moved:
            power += 3
        if u.kind == "wolf" and target.hp * 2 < target.full:
            power += 2
        for ally in self.living(u.side):
            if ally.kind == "captain" and distance(ally.pos, u.pos, 8) == 1:
                power += 2
        if roll % 11 == 0:
            power += 4
        defense = target.armor
        if self.ground[target.pos] == 1 and u.reach > 1:
            defense += 2
        if target.kind == "shield" and u.reach > 1:
            defense += 2
        self.record(5, u.id, target.id, roll % 11)
        self.wound(target, max(1, power - defense))
        if u.kind == "shaman":
            target.poison = 3
        if u.kind == "brute" and roll % 4 == 0:
            target.stun = True

    def run(self):
        order = sorted(self.units, key=lambda u: (-u.speed, u.id))
        for _ in range(12):
            if not self.living(0) or not self.living(1):
                break
            self.rounds += 1
            self.record(6, self.rounds)
            for unit in order:
                if unit.hp and self.living(1 - unit.side):
                    self.take_turn(unit)
        a, b = (sum(u.hp for u in self.living(side)) for side in (0, 1))
        return [int(a > b), self.rounds, a, b, self.damage, self.healing, self.steps, self.log]


class Tile:
    def __init__(self, terrain, fertility):
        self.terrain = terrain
        self.soil = fertility
        self.wet = 50
        self.dirt = self.fire = 0
        self.install("empty")

    def install(self, kind):
        self.kind = kind
        self.level = int(kind != "empty")
        self.hp = 100 * self.level
        self.enabled = True
        self.priority = 5
        self.worked = self.idle = 0

    def usable(self):
        return self.hp >= 25 and not self.fire and self.enabled

    def data(self):
        return [self.terrain, self.soil, self.wet, self.dirt, self.fire,
                BUILDINGS.index(self.kind), self.level, self.hp, int(self.enabled),
                self.priority, self.worked, self.idle]


def routes(tiles):
    dist = [-1] * 144
    prev = [-1] * 144
    q = deque([78])
    dist[78] = 0
    while q:
        here = q.popleft()
        for i in neighbors(here):
            if dist[i] >= 0:
                continue
            dist[i] = dist[here] + 1
            prev[i] = here
            if tiles[i].kind == "road" and tiles[i].usable():
                q.append(i)
    return dist, prev


class Reject(Exception):
    pass


def require(ok, why):
    if not ok:
        raise Reject(why)


class Town:
    def __init__(self, seed):
        self.seed = seed
        self.rng = Stream(seed)
        self.tiles = []
        for i in range(144):
            x, y = i % 12, i // 12
            r = self.rng.draw() % 20
            t = 3 if x in (0, 11) or y in (0, 11) else (
                0 if r < 8 else 1 if r < 12 else 2 if r < 16 else 4 if r < 18 else 5)
            tile = Tile(t, 20 + self.rng.draw() % 71)
            if x in (2, 6, 9) or y in (2, 6, 9):
                tile.install("road")
            if i in START:
                kind, tile.terrain = START[i]
                tile.install(kind)
            if i == 78:
                tile.install("hall")
            self.tiles.append(tile)
        self.stock = {k: ITEM[k][0] for k in GOODS}
        self.price = {k: ITEM[k][1] for k in GOODS}
        self.demand = dict.fromkeys(GOODS, 0)
        self.known = set()
        self.goals = set()
        self.day = self.policy = self.weather = 0
        self.override = -1
        self.auto = False
        self.people, self.money, self.morale, self.health = 42, 200, 70, 80
        self.science = self.fame = self.deaths = self.sold = 0
        self.wins = self.defeats = self.produced = self.lost = 0
        self.complete = self.missed = self.event = 0
        self.combat = 17
        self.order = None
        self.labor = [0] * 7
        self.history = []

    def services(self):
        dist, _ = routes(self.tiles)
        totals = dict.fromkeys(BUILDINGS, 0)
        for i, tile in enumerate(self.tiles):
            if tile.usable() and dist[i] >= 0:
                totals[tile.kind] += tile.level
        return totals

    def standing(self):
        return sum(t.kind not in CORE and t.hp > 0 for t in self.tiles)

    def score(self):
        return (self.people * 8 + self.money // 10 + self.fame * 5 + self.health
                + self.morale + self.standing() * 3 + len(self.known) * 25
                + len(self.goals) * 40 + self.complete * 15 + self.wins * 30)

    def data(self):
        yield from [self.seed, self.rng.state, self.day, self.policy, self.weather,
                    self.override + 1, int(self.auto), self.people, self.money,
                    self.morale, self.health, self.science, self.fame, self.deaths,
                    self.sold, self.wins, self.defeats, self.produced, self.lost,
                    self.complete, self.missed, self.event, self.combat]
        yield from self.labor
        yield from self.order or (0, 0, 0, 0)
        for k in GOODS:
            yield from (self.stock[k], self.price[k], self.demand[k])
        for tech in TECH:
            yield int(tech in self.known)
        for i in range(16):
            yield int(i in self.goals)
        for t in self.tiles:
            yield from t.data()

    def status(self):
        return (f"day={self.day} people={self.people} coins={self.money} "
                f"morale={self.morale} health={self.health} science={self.science} "
                f"fame={self.fame} score={self.score()} weather={WEATHER[self.weather]} "
                f"policy={POLICY[self.policy]}")

    def learn(self, topic):
        science, money, need, item, cost, fame = STUDY[topic]
        require(topic not in self.known, "known")
        require(need == "-" or need in self.known, "prerequisite")
        require(self.science >= science, "science")
        require(self.money >= money and self.stock[item] >= cost, "cost")
        self.science -= science
        self.money -= money
        self.stock[item] -= cost
        self.fame += fame
        self.known.add(topic)

    def quote(self, i, k, dist=None):
        tile = self.tiles[i]
        require(k not in ("hall", "empty"), "kind")
        require(tile.kind == "empty", "occupied")
        require(not tile.fire, "fire")
        site, wood, stone, money, *rest = PLAN[k]
        need = PLAN[k][8]
        require(need == "-" or need in self.known, "locked")
        require(site == "." or "pfhcmb"[tile.terrain] in site, "terrain")
        if k != "road":
            require((dist if dist is not None else routes(self.tiles)[0])[i] >= 0, "route")
        if tile.terrain in (2, 5):
            stone += 2
        if tile.terrain == 4:
            wood += 2
        if "engineering" in self.known:
            money = max(1, money - 4)
        return wood, stone, money

    def pay(self, wood, stone, money):
        require(self.stock["wood"] >= wood and self.stock["stone"] >= stone
                and self.money >= money, "cost")
        self.stock["wood"] -= wood
        self.stock["stone"] -= stone
        self.money -= money

    def build(self, i, k):
        self.pay(*self.quote(i, k))
        self.tiles[i].install(k)

    def modify(self, i, op, priority=0):
        t = self.tiles[i]
        require(t.kind not in ("hall", "empty"), "kind")
        if op == "repair":
            require(t.hp < 100 or t.fire, "intact")
            cost = (100 - t.hp + 9) // 10
            self.pay(cost, cost // 2, cost + 2 * t.fire)
            t.hp, t.fire = 100, 0
        elif op == "improve":
            require(t.kind != "road", "kind")
            require(t.level < 3, "limit")
            require(t.usable(), "inactive")
            wood, stone, cost = PLAN[t.kind][1:4]
            require(self.stock["tools"] >= t.level, "tools")
            self.pay(wood * t.level, stone * t.level, 2 * cost)
            self.stock["tools"] -= t.level
            t.level += 1
            t.hp = 100
        elif op == "remove":
            wood, stone = PLAN[t.kind][1:3]
            self.stock["wood"] += wood * t.level // 2
            self.stock["stone"] += stone * t.level // 2
            t.install("empty")
        elif op == "toggle":
            t.enabled = not t.enabled
        elif op == "priority":
            t.priority = priority

    def sites(self, k):
        dist, _ = routes(self.tiles)
        candidates = []
        for i, t in enumerate(self.tiles):
            if t.kind != "empty" or t.fire:
                continue
            try:
                self.quote(i, k, dist)
            except Reject:
                continue
            value = 100 - 3 * dist[i] - t.dirt
            if k in ("farm", "garden", "flax"):
                value += t.soil + t.wet // 2
            if k in ("house", "inn", "school", "market"):
                value += sum(20 for j in neighbors(i) if self.tiles[j].kind == "park")
            if k in ("pit", "mine") and t.terrain == 5:
                value += 20
            if k == "road":
                if dist[i] < 0:
                    continue
                value += sum(10 for j in neighbors(i) if dist[j] < 0)
            candidates.append((-value, i))
        return [i for _, i in sorted(candidates)]

    def site(self, k):
        found = self.sites(k)
        return found[0] if found else -1

    def trade(self, buying, k, qty):
        market = self.services()["market"]
        rate = max(1, self.price[k] // (8 + market + (3 if "trade" in self.known else 0)))
        if buying:
            charge = (self.price[k] + rate) * qty
            require(self.money >= charge, "coins")
            self.money -= charge
            self.stock[k] += qty
            self.demand[k] += qty
        else:
            require(self.stock[k] >= qty, "stock")
            self.stock[k] -= qty
            self.money += max(1, self.price[k] - rate) * qty
            self.demand[k] -= qty
            self.sold += qty

    def post(self, kind, quantity, days):
        require(self.order is None, "busy")
        reward = (self.price[kind] + 4) * quantity
        self.order = [GOODS.index(kind), quantity, self.day + days, reward]

    def storm(self, center, radius):
        for i, t in enumerate(self.tiles):
            d = distance(i, center)
            if i != 78 and d <= radius:
                t.wet = bounded(t.wet + 20)
                t.fire = 0
                t.hp = max(0, t.hp - (radius - d + 1) * 7)

    def risk(self, i):
        t = self.tiles[i]
        if i == 78 or t.kind == "empty":
            return 0
        nearby = sum(self.tiles[j].fire > 0 for j in neighbors(i))
        return bounded(40 - t.wet // 2 + t.dirt // 4 + 18 * nearby
                       + (12 if t.terrain == 1 else 0) - self.services()["watch"] * 4)

    def climate(self, season, draws):
        roll = draws[0] % 10
        calendar = ["0011112355", "0001222235", "0001112335", "0044444155"]
        self.weather = int(calendar[season][roll]) if self.override == -1 else self.override
        self.override = -1
        w = self.weather
        change = [1, 9, -10, 17, -4, 3][w] + [2, -3, 1, -1][season]
        snapshot = [(t.dirt, t.fire) for t in self.tiles]
        for i, t in enumerate(self.tiles):
            if i == 78:
                continue
            adjacent = neighbors(i)
            local = 3 if t.terrain in (3, 4) else -2 if t.terrain == 5 else 0
            t.wet = bounded(t.wet + change + local)
            t.dirt = max(0, (4 * t.dirt + sum(snapshot[j][0] for j in adjacent))
                            // (4 + len(adjacent)) - (3 if w == 1 else 1))
            grow = 2 if 35 <= t.wet <= 80 else -2
            if t.kind == "park":
                grow += 3
                t.dirt = max(0, t.dirt - 5)
            t.soil = bounded(t.soil + grow - t.dirt // 20)
            if w in (1, 3):
                t.fire = max(0, t.fire - 2)
            if t.fire:
                t.hp = max(0, t.hp - 12)
                t.fire -= 1
                t.dirt = bounded(t.dirt + 6)
            elif t.kind != "empty" and t.wet < 60 and w not in (1, 3):
                if any(snapshot[j][1] for j in adjacent) and (draws[1] + i * 19) % 7 < 2:
                    t.fire = 2
            if w == 3 and (draws[2] + i * 23) % 13 == 0:
                t.hp = max(0, t.hp - 8)

    def event_of_day(self, draws):
        self.event = 0
        if self.day % 5:
            return
        self.event = 1 + draws[3] % 12
        k = GOODS[draws[4] % len(GOODS)]
        power = 3 + draws[5] % 7
        target = draws[2] % 144
        if self.event == 1:
            self.stock[k] += 2 * power
        elif self.event == 2:
            self.storm(target, 2)
        elif self.event == 3:
            self.people += power // 2
            self.fame += 1
        elif self.event == 4:
            self.money += power * 3
            self.science += power
        elif self.event == 5:
            ward = self.services()["clinic"]
            self.health = bounded(self.health - max(0, power * 2 - 4 * ward))
        elif self.event == 6:
            t = self.tiles[target]
            if t.kind not in ("hall", "empty"):
                t.fire = 3
        elif self.event == 7:
            self.price[k] = min(100, self.price[k] + power)
        elif self.event == 8:
            self.morale = bounded(self.morale + power)
            self.stock["bread"] = max(0, self.stock["bread"] - power)
        elif self.event == 9:
            self.money = max(0, self.money - power * 4)
        elif self.event == 10:
            for t in self.tiles:
                if t.kind in ("farm", "garden", "flax"):
                    t.soil = max(0, t.soil - power * 3)
        elif self.event == 11:
            self.stock["arms"] += power
            self.stock["tools"] += power
        elif not self.order:
            self.post(k, power, 4)

    def governor(self, draws):
        s = self.services()
        if self.health < 55 or self.morale < 45:
            self.policy = 3
        elif self.day % 12 >= 10:
            self.policy = 4
        elif self.people < 35:
            self.policy = 1
        elif len(self.known) < 7:
            self.policy = 5
        else:
            self.policy = 2 if self.day % 3 else 0
        broken = [(t.hp - 15 * t.fire, i) for i, t in enumerate(self.tiles)
                  if t.kind not in ("empty", "hall") and (t.hp < 65 or t.fire)]
        if broken:
            try:
                self.modify(min(broken)[1], "repair")
            except Reject:
                pass
        for topic in TECH:
            try:
                self.learn(topic)
                break
            except Reject:
                pass
        if not self.order and self.day % 4 == 0:
            self.post(GOODS[draws[3] % len(GOODS)], 2 + draws[4] % 10, 3)
        for k in GOODS:
            excess = self.stock[k] - ITEM[k][2] * 2
            if excess > 0 and k not in ("stone", "wood"):
                self.trade(False, k, min(excess, 8))
        for k in ["water", "bread", "wood", "stone", "tools", "coal"]:
            if self.stock[k] < ITEM[k][2] // 3 and self.money > 80:
                try:
                    self.trade(True, k, min(12, (self.money - 50) // (self.price[k] + 3)))
                except Reject:
                    pass
        if self.day % 2:
            return
        wants = []
        if self.people >= s["house"] * 9:
            wants.append("house")
        for k, g in [("well", "water"), ("oven", "bread"), ("mill", "flour"),
                     ("farm", "grain"), ("camp", "wood"), ("pit", "stone")]:
            if self.stock[g] < ITEM[g][2] and s[k] < 3:
                wants.append(k)
        for k in ["mine", "forge", "smith", "kiln", "flax", "weaver", "clinic",
                  "watch", "tower", "press", "glassworks", "armory", "pump",
                  "lab", "inn", "guild", "park"]:
            if not s[k]:
                wants.append(k)
        wants.append(DRAW_ORDER[draws[5] % len(DRAW_ORDER)])
        for kind in wants:
            if PLAN[kind][8] != "-" and PLAN[kind][8] not in self.known:
                continue
            i = self.site(kind)
            if i >= 0:
                try:
                    self.build(i, kind)
                    return
                except Reject:
                    pass
        for k in UPGRADES:
            for i, t in enumerate(self.tiles):
                if t.kind == k and t.level < 3:
                    try:
                        self.modify(i, "improve")
                        return
                    except Reject:
                        pass

    def bonus(self, tile, kind):
        amount = 0
        if kind in ("farm", "garden", "flax"):
            amount += tile.soil // 30
            if self.weather == 4:
                amount -= 3
            if tile.wet < 25:
                amount -= 4
            if "irrigation" in self.known:
                amount += 2
        if kind == "pier":
            amount += 2 if "navigation" in self.known else 0
            if self.weather in (3, 5):
                amount -= 4
        if kind in ("well", "pump"):
            amount += tile.wet // 20 - 3
        if kind in ("pit", "mine") and tile.terrain == 5:
            amount += 2
        if kind in ("mill", "oven", "forge", "smith", "weaver", "kiln", "armory"):
            amount += BONUS[POLICY[self.policy]][3]
        return amount

    def production(self):
        dist, _ = routes(self.tiles)
        work = sorted((t.priority, dist[i], i) for i, t in enumerate(self.tiles)
                      if t.kind not in PASSIVE and t.usable() and dist[i] >= 0)
        available = self.people * (60 + self.health // 3) // 100
        staff = available
        power = 0
        active = short = cash = energy = supplies = 0
        for _, _, i in work:
            t = self.tiles[i]
            k = t.kind
            level = t.level
            jobs, fee, draw, waste, need, inputs, outputs = PLAN[k][4:]
            t.idle += 1
            if jobs * level > staff:
                short += 1
                continue
            if fee * level > self.money:
                cash += 1
                continue
            if draw * level > power:
                energy += 1
                continue
            missing = False
            for key, amount in inputs.items():
                if self.stock[key] < amount * level:
                    self.demand[key] += amount * level - self.stock[key]
                    missing = True
            if missing:
                supplies += 1
                continue
            for key, amount in inputs.items():
                self.stock[key] -= amount * level
            active += 1
            t.idle -= 1
            t.worked += 1
            self.money -= fee * level
            power -= draw * level
            staff -= jobs * level
            extra = self.bonus(t, k)
            for key, amount in outputs.items():
                quantity = max(0, amount + extra) * level
                self.stock[key] += quantity
                self.produced += quantity
            if k == "tower":
                power += 10 * level
            elif k == "school":
                self.science += 3 * level
            elif k == "lab":
                self.science += 9 * level
            elif k == "market":
                self.money += 4 * level
            elif k == "inn":
                self.money += (6 + self.fame // 20) * level
            elif k == "guild":
                self.fame += level
                self.money += 10 * level
            elif k in ("farm", "flax", "garden"):
                t.soil = max(0, t.soil - 3 * level)
                t.wet = max(0, t.wet - 6 * level)
            t.dirt = bounded(t.dirt + waste * level)
            if t.worked % (6 if "engineering" in self.known else 4) == 0:
                t.hp = max(0, t.hp - 3)
        self.science += BONUS[POLICY[self.policy]][4] + 1 + int("academy" in self.known) * 3
        self.labor = [available, staff, active, short, cash, energy, supplies]

    def consume(self, key, quantity):
        used = min(self.stock[key], quantity)
        self.stock[key] -= used
        missing = quantity - used
        self.demand[key] += missing
        return missing

    def households(self, season, s):
        tax, mood, _, _, _, arrival = BONUS[POLICY[self.policy]]
        capacity = 8 + 10 * s["house"]
        crowd = max(0, self.people - capacity)
        thirsty = self.consume("water", (self.people + 1) // 2)
        hungry = self.consume("bread", (self.people + 2) // 3)
        hungry = self.consume("fish", hungry)
        cold = self.consume("wood", (self.people + 7) // 8) if season == 3 else 0
        medicine = 0
        if self.health < 80 and self.stock["tonic"] > 0:
            self.stock["tonic"] -= 1
            medicine = 4
        clothed = 0
        if self.day % 5 == 0:
            clothed = 2 if not self.consume("cloth", (self.people + 19) // 20) else -2
        filth = sum(t.dirt for t in self.tiles) // 240
        care = s["clinic"] + int("sanitation" in self.known) * 2
        self.health = bounded(self.health + 1 + care + medicine - thirsty - hungry
                              - cold - filth - crowd // 4)
        self.morale = bounded(self.morale + mood + clothed + min(3, s["park"])
                              + int(self.health >= 75) - int(self.health < 50) * 3
                              - hungry * 2 - thirsty - cold - crowd // 3)
        self.money += self.people * tax // 10
        if self.health < 35:
            deaths = min(self.people, 1 + (35 - self.health) // 10)
            self.people -= deaths
            self.deaths += deaths
        if self.morale < 30:
            self.people = max(0, self.people - 2)
        elif self.morale >= 65 and self.health >= 60:
            self.people += min(max(0, capacity - self.people), 1 + arrival + self.fame // 50)

    def settle(self, s, draws):
        if self.order:
            item, qty, deadline, reward = self.order
            key = GOODS[item]
            if self.stock[key] >= qty:
                self.stock[key] -= qty
                self.money += reward
                self.fame += 3
                self.complete += 1
                self.order = None
            elif deadline <= self.day:
                self.missed += 1
                self.fame = max(0, self.fame - 2)
                self.order = None
        for i, key in enumerate(GOODS):
            _, base, reserve, room, spoil = ITEM[key]
            change = 2 if self.stock[key] < reserve else -1 if self.stock[key] > 2 * reserve else 0
            change += max(-3, min(3, self.demand[key] // 4))
            change += (draws[1] + i * 31) % 3 - 1
            if self.price[key] < base:
                change += 1
            if self.price[key] > base:
                change -= 1
            self.price[key] = max(2, min(base * 3 + 2, self.price[key] + change))
            self.demand[key] = 0
            amount = self.stock[key]
            if self.day % 7 == 0:
                amount -= amount * spoil // 100
            amount = min(amount, reserve * 3 + room * s["depot"])
            self.lost += self.stock[key] - amount
            self.stock[key] = amount

    def raid(self, key):
        s = self.services()
        strength = min(18, 2 * s["watch"] + self.stock["arms"] // 6
                       + BONUS[POLICY[self.policy]][2] + int("guard" in self.known) * 2)
        result = Battle(key, strength).run()
        self.combat = add(self.combat, result[-1])
        self.stock["arms"] = max(0, self.stock["arms"] - 2)
        if result[0]:
            self.wins += 1
            self.money += 28
            self.fame += 5
            self.stock["spice"] += 3
        else:
            self.defeats += 1
            self.money = max(0, self.money - 20)
            self.morale = max(0, self.morale - 8)
            self.storm(key % 144, 1)
        return numbers(result)

    def milestones(self):
        goals = [self.people >= 50, self.people >= 85, self.stock["bread"] >= 120,
                 self.money >= 400, self.health == 100, self.morale == 100,
                 self.science >= 100, self.fame >= 50, self.wins >= 3,
                 self.sold >= 300, self.complete >= 8, self.produced >= 3000,
                 self.standing() >= 30, len(self.known) >= 10, self.day >= 60,
                 self.day >= 120 and self.deaths == 0]
        for i, achieved in enumerate(goals):
            if achieved and i not in self.goals:
                self.goals.add(i)
                self.fame += i % 4 + 1
                self.money += 5 + i

    def step(self):
        self.day += 1
        season = (self.day - 1) // 15 % 4
        draws = [self.rng.draw() for _ in range(6)]
        self.climate(season, draws)
        self.event_of_day(draws)
        if self.auto:
            self.governor(draws)
        s = self.services()
        self.production()
        self.households(season, s)
        self.settle(s, draws)
        if self.auto and self.day % 10 == 0:
            self.ship(draws[2] % 100000 + 1, 24 + 2 * s["pier"], True)
        if self.day % 12 == 0:
            self.raid(draws[0] % 100000 + 1)
        self.milestones()
        self.history.append([self.day, self.people, self.money, self.health, self.morale,
                             self.produced, self.score(), digest(self.data())])

    def port(self, key):
        rng = Stream(key * 41 + self.day + 1)
        return [max(1, ITEM[k][1] + rng.draw() % 16 - 6
                    + int("navigation" in self.known) * 2) for k in GOODS]

    def ship(self, key, capacity, apply):
        quotes = self.port(key)
        # One DP row per item. Save the parcel counts to reconstruct a hold.
        gains = [0] * (capacity + 1)
        chosen = []
        for i, k in enumerate(GOODS):
            available = max(0, self.stock[k] - ITEM[k][2])
            weight = 1 + i % 4
            change = list(gains)
            picked = [0] * (capacity + 1)
            for space in range(capacity + 1):
                for copies in range(1, min(available, space // weight) + 1):
                    money = gains[space - weight * copies] + quotes[i] * copies
                    if money > change[space]:
                        change[space] = money
                        picked[space] = copies
            chosen.append(picked)
            gains = change
        net = gains[capacity] - (5 if "trade" in self.known else 12)
        load = [0] * len(GOODS)
        if net > 0:
            space = capacity
            for i in reversed(range(len(GOODS))):
                copies = chosen[i][space]
                load[i] = copies
                space -= copies * (1 + i % 4)
            if apply:
                self.money += net
                self.sold += sum(load)
                self.fame += 1
                for k, qty in zip(GOODS, load):
                    self.stock[k] -= qty
        return f"net={max(0, net)} cargo={numbers(load)}"

    def path(self, start, end):
        def cost(i):
            t = self.tiles[i]
            if t.fire or (t.terrain == 4 and t.wet >= 90) or (t.kind != "empty" and not t.hp):
                return None
            if t.kind in ("road", "hall") and t.usable():
                return 1
            return [2, 4, 5, 3, 6, 7][t.terrain] + t.dirt // 25 + int(t.kind != "empty")

        if cost(start) is None:
            return "blocked"
        best = {start: 0}
        done = set()
        parent = {}
        while len(best) > len(done):
            u = min(set(best) - done, key=lambda i: (best[i], i))
            done.add(u)
            if u == end:
                path = [u]
                while path[-1] != start:
                    path.append(parent[path[-1]])
                return f"cost={best[u]} path={numbers(reversed(path))}"
            for v in neighbors(u):
                charge = cost(v)
                if charge and best[u] + charge < best.get(v, 1000000):
                    best[v] = best[u] + charge
                    parent[v] = u
        return "blocked"

    def bridges(self):
        dist = routes(self.tiles)[0]
        serviced = [i for i, t in enumerate(self.tiles) if t.kind not in CORE
                    and t.usable() and dist[i] >= 0]
        bridges = []
        for i, t in enumerate(self.tiles):
            if t.kind == "road" and t.usable() and dist[i] >= 0:
                t.enabled = False
                disconnected = routes(self.tiles)[0]
                t.enabled = True
                loss = sum(disconnected[k] < 0 for k in serviced)
                if loss:
                    bridges.append(f"{i}:{loss}")
        return numbers(bridges)

    def district(self, center, radius):
        dist = routes(self.tiles)[0]
        area = [i for i in range(144) if distance(i, center) <= radius]
        tiles = [self.tiles[i] for i in area]
        buildings = sum(t.kind not in CORE for t in tiles)
        connected = sum(dist[i] >= 0 for i in area)
        wet = sum(t.wet for t in tiles) // len(area)
        soil = sum(t.soil for t in tiles) // len(area)
        dirt = sum(t.dirt for t in tiles) // len(area)
        damage = sum(100 - t.hp for t in tiles if t.kind != "empty")
        return (f"area={len(area)} built={buildings} reached={connected} moisture={wet} "
                f"soil={soil} dirt={dirt} damage={damage}")

    def supply(self, item, wanted):
        stock = self.stock.copy()
        missing = dict.fromkeys(GOODS, 0)
        cycles = dict.fromkeys(BUILDINGS, 0)

        def make(k, n, chain):
            used = min(stock[k], n)
            stock[k] -= used
            remaining = n - used
            if not remaining:
                return
            recipe = next((b for b in BUILDINGS if k in PLAN[b][-1]), None)
            if not recipe or k in chain:
                missing[k] += remaining
                return
            inputs, outputs = PLAN[recipe][-2:]
            batches = (remaining + outputs[k] - 1) // outputs[k]
            cycles[recipe] += batches
            for raw, qty in inputs.items():
                make(raw, qty * batches, chain + [k])
            for output, qty in outputs.items():
                stock[output] += qty * batches
            stock[k] -= remaining

        make(item, wanted, [])
        price = sum(missing[g] * self.price[g] for g in GOODS)
        jobs, coins, power = (sum(PLAN[b][p] * cycles[b] for b in BUILDINGS)
                              for p in [4, 5, 6])
        return (f"staff={jobs} coins={coins+price} energy={power} "
                f"cycles={numbers(cycles.values())} buy={numbers(missing.values())}")

    def plan(self, topic):
        needed = []
        while topic != "-" and topic not in self.known:
            needed.append(topic)
            topic = STUDY[topic][2]
        needed.reverse()
        materials = dict.fromkeys(GOODS, 0)
        science = money = 0
        for topic in needed:
            s, m, _, k, qty, _ = STUDY[topic]
            science += s
            money += m
            materials[k] += qty
        return (f"topics={numbers(needed)} science={science} coins={money} "
                f"goods={numbers(materials.values())}")

    def drill(self, key, count):
        strength = min(18, 2 * self.services()["watch"] + self.stock["arms"] // 6
                       + BONUS[POLICY[self.policy]][2] + int("guard" in self.known) * 2)
        results = [Battle(key + i, strength).run() for i in range(count)]
        wins = sum(r[0] for r in results)
        worst = min(r[2] - r[3] for r in results)
        rounds = sum(r[1] for r in results)
        log = digest(r[-1] for r in results)
        return f"wins={wins} worst={worst} rounds={rounds} checksum={log}"

    def prospect(self, days):
        scores = []
        for p in range(len(POLICY)):
            island = deepcopy(self)
            island.auto = False
            island.policy = p
            for _ in range(days):
                island.step()
            scores.append(island.score())
        best = scores.index(max(scores))
        return f"best={POLICY[best]} scores={numbers(scores)}"

    def trend(self, days):
        recent = self.history[-days:]
        if not recent:
            return "none"
        result = []
        for field in range(1, 7):
            values = [row[field] for row in recent]
            result.append(numbers([min(values), max(values), sum(values) // len(values),
                                   values[-1] - values[0]]))
        return " ".join(result)


def number(s, lo, hi):
    require(s.isascii() and s.isdigit() and len(s) <= 9, "number")
    v = int(s)
    require(lo <= v <= hi, "range")
    return v


def choice(s, options):
    require(s in options, "name")
    return s


ARITY = [
    "save restore status digest score map book tech sites services goals prices labor cancel bridges begin commit rollback",
    "new auto policy weather step preview improve repair remove toggle site route learn fund study ignite raid cell stock history trend inspect risk port plan prospect",
    "build priority quote buy sell grant terrain damage storm battle path district zone supply drill offer export",
    "order"
]


class Session:
    def __init__(self):
        self.town = Town(97)
        self.backup = None
        self.transaction = None

    def command(self, text):
        try:
            return self.execute(text.split())
        except Reject as err:
            return f"error {err}"

    def execute(self, words):
        cmd, *args = words
        require(len(args) < 4 and cmd in ARITY[len(args)].split(), "syntax")
        t = self.town
        if cmd in ("new", "save", "restore", "begin"):
            require(self.transaction is None, "transaction")
        if cmd == "new":
            self.town = Town(number(args[0], 1, 1000000))
            self.backup = None
        elif cmd == "begin":
            self.transaction = deepcopy(t)
        elif cmd in ("commit", "rollback"):
            require(self.transaction is not None, "transaction")
            if cmd == "rollback":
                self.town = self.transaction
            self.transaction = None
        elif cmd == "save":
            self.backup = deepcopy(t)
        elif cmd == "restore":
            require(self.backup is not None, "empty")
            self.town = deepcopy(self.backup)
        elif cmd == "auto":
            t.auto = choice(args[0], ["on", "off"]) == "on"
        elif cmd == "policy":
            t.policy = POLICY.index(choice(args[0], POLICY))
        elif cmd == "weather":
            t.override = WEATHER.index(choice(args[0], WEATHER))
        elif cmd in ("step", "preview"):
            n = number(args[0], 1, 365)
            target = t if cmd == "step" else deepcopy(t)
            for _ in range(n):
                target.step()
            return target.status()
        elif cmd in ("build", "quote"):
            i = number(args[0], 0, 143)
            kind = choice(args[1], BUILDINGS)
            if cmd == "quote":
                return numbers(t.quote(i, kind))
            t.build(i, kind)
        elif cmd in ("improve", "repair", "remove", "toggle", "priority"):
            i = number(args[0], 0, 143)
            priority = number(args[1], 0, 9) if cmd == "priority" else 0
            t.modify(i, cmd, priority)
        elif cmd in ("site", "zone"):
            kind = choice(args[0], BUILDINGS)
            count = number(args[1], 1, 144) if cmd == "zone" else 1
            return numbers(t.sites(kind)[:count])
        elif cmd == "route":
            i = number(args[0], 0, 143)
            dist, prev = routes(t.tiles)
            if dist[i] < 0:
                return "blocked"
            path = [i]
            while path[-1] != 78:
                path.append(prev[path[-1]])
            return numbers(reversed(path))
        elif cmd in ("buy", "sell", "grant", "supply", "order"):
            k = choice(args[0], GOODS)
            qty = number(args[1], 1, 1000000)
            if cmd == "order":
                t.post(k, qty, number(args[2], 1, 365))
            elif cmd == "grant":
                t.stock[k] += qty
            elif cmd == "supply":
                return t.supply(k, qty)
            else:
                t.trade(cmd == "buy", k, qty)
        elif cmd in ("fund", "study"):
            n = number(args[0], 1, 1000000)
            if cmd == "fund":
                t.money += n
            else:
                t.science += n
        elif cmd in ("learn", "plan"):
            topic = choice(args[0], TECH)
            if cmd == "plan":
                return t.plan(topic)
            t.learn(topic)
        elif cmd == "cancel":
            require(t.order is not None, "empty")
            t.order = None
        elif cmd in ("terrain", "ignite", "damage", "storm"):
            i = number(args[0], 0, 143)
            tile = t.tiles[i]
            if cmd == "terrain":
                code = GROUND.index(choice(args[1], GROUND))
                require(tile.kind == "empty", "occupied")
                tile.terrain = code
            elif cmd == "storm":
                t.storm(i, number(args[1], 0, 6))
            else:
                require(tile.kind not in ("hall", "empty"), "kind")
                if cmd == "ignite":
                    tile.fire = 3
                else:
                    tile.hp = max(0, tile.hp - number(args[1], 1, 100))
        elif cmd in ("raid", "battle", "drill", "port", "offer", "export"):
            key = number(args[0], 1, 100000)
            if cmd == "raid":
                return t.raid(key)
            if cmd == "battle":
                return numbers(Battle(key, number(args[1], 0, 18)).run())
            if cmd == "drill":
                return t.drill(key, number(args[1], 1, 64))
            if cmd == "port":
                return numbers(t.port(key))
            return t.ship(key, number(args[1], 1, 120), cmd == "export")
        elif cmd in ("path", "district"):
            i = number(args[0], 0, 143)
            if cmd == "path":
                return t.path(i, number(args[1], 0, 143))
            return t.district(i, number(args[1], 0, 22))
        elif cmd in ("cell", "risk"):
            i = number(args[0], 0, 143)
            if cmd == "risk":
                return str(t.risk(i))
            return numbers(t.tiles[i].data())
        elif cmd == "status":
            return t.status()
        elif cmd == "digest":
            return str(digest(t.data()))
        elif cmd == "score":
            return str(t.score())
        elif cmd == "map":
            board = "".join(SYMBOLS[BUILDINGS.index(u.kind)] for u in t.tiles)
            return "\n".join(board[i:i+12] for i in range(0, 144, 12))
        elif cmd == "stock":
            k = choice(args[0], GOODS)
            return numbers([t.stock[k], t.price[k], t.demand[k]])
        elif cmd == "book":
            return numbers(t.stock.values())
        elif cmd == "prices":
            return numbers(t.price.values())
        elif cmd == "tech":
            return numbers(k for k in TECH if k in t.known)
        elif cmd == "sites":
            return numbers(sum(u.kind == k for u in t.tiles) for k in BUILDINGS)
        elif cmd == "services":
            return numbers(t.services().values())
        elif cmd == "goals":
            return numbers(sorted(t.goals))
        elif cmd == "labor":
            return numbers(t.labor)
        elif cmd in ("history", "trend"):
            n = number(args[0], 1, 365)
            if cmd == "history":
                return " ".join(numbers(row) for row in t.history[-n:]) or "none"
            return t.trend(n)
        elif cmd == "inspect":
            k = choice(args[0], BUILDINGS)
            return " ".join(rows("buildings")[BUILDINGS.index(k)])
        elif cmd == "bridges":
            return t.bridges()
        elif cmd == "prospect":
            return t.prospect(number(args[0], 1, 60))
        else:
            raise AssertionError(cmd)
        return "ok"


def benchmark(days):
    people = score = coins = buildings = 0
    checksum = 17
    for day in range(days):
        if not day % 120:
            town = Town(97 + day // 120 * 7919)
            town.auto = True
        town.step()
        people += town.people
        score += town.score()
        coins += town.money
        buildings += town.standing()
        checksum = add(checksum, town.history[-1][-1])
    return (f"settlement_sim days={days} people={people} score={score} coins={coins} "
            f"buildings={buildings} checksum={checksum}")
