# Settlement Sim

Run a frontier town through successive seasons. Plan its streets, convert
raw materials into goods, keep households fed and run expeditions. A
governor can play unattended. The scenario console uses the same rules.

This is original code and data for this repository under MIT. No files,
clock values or network services contribute to a campaign. Use integer
arithmetic throughout, floor division and nonnegative remainders. The
executable rules in `reference.py` supply precise equations, command
formats, tie breaks and output spelling where the prose leaves a choice.
They are a single-threaded test model. Binaries do not load Python or
read this document.

## Interface

- `settlement_sim N` plays N days. The benchmark accepts 1 to 1,000,000.
  Start a fresh island every 120 days, including day one. Campaigns are
  numbered from zero. Seed campaign i with 97 + i * 7919. Turn on the
  governor. After each day, add today's population, score, coins and the
  number of standing buildings to four running totals. Append the daily
  state digest to the benchmark checksum. A checksum starts at 17 and
  appends x as (old * 65599 + x) modulo 1000000007.
- Print one newline-terminated line with decimal integers and single
  spaces. The order is `settlement_sim days=N people=P score=S coins=C buildings=B checksum=H`.
- `settlement_sim script PATH` reads a UTF-8 scenario. Start seed 97 on
  day zero with the governor off. Ignore blank lines and lines starting
  with # after stripping whitespace. Split on whitespace. Each command
  prints its answer and a newline. A failed command prints `error CODE`
  and leaves the town unchanged. Continue with the next command.
- Names and keywords are lowercase ASCII. Numbers are decimal integers.
  A script has at most 10,000 commands and at most 50,000 simulated days
  per island. Only valid invocations and readable scenario files are tested.
  Invalid commands inside a readable file are tested.

Ordinary implementations use a row-major array of tiles and indexed
stocks, prices and counters. Visit tiles in increasing index order except
where a priority order is stated. Use breadth-first search for the road
network and for the walking distance through combat terrain. Each battle
has its own deterministic board. No random generator is shared between
battles, events or campaigns.

## Data

All table rows are ordered, zero-based, with no implicit entry before
the first row. Resource rows list name, initial stock, base price,
reserve for the governor, storage per depot and spoilage in percent at
the end of a week. There is no debt. Currency, science, fame and
population are separate counters. The market has no finite inventory.

```goods
water 170 2 110 90 1
grain 80 4 36 50 3
flour 30 6 16 25 4
bread 94 10 54 40 12
fish 50 8 22 32 19
wood 175 5 60 60 0
stone 130 6 45 50 0
ore 36 9 12 32 0
coal 38 7 12 36 0
iron 26 16 12 22 0
tools 30 25 12 20 0
fiber 42 5 12 36 2
cloth 24 13 10 28 0
herbs 30 9 9 24 6
tonic 15 24 8 14 2
bricks 32 11 10 30 0
glass 18 17 8 18 0
arms 12 34 6 14 0
books 9 32 4 14 0
spice 7 30 3 12 3
```

Terrain order is plain, forest, hill, coast, marsh and basalt. Site
codes are p, f, h, c, m and b. The list of allowed sites concerns
construction, including by the governor. A dot is an unrestricted site.
The building columns are name, allowed sites, wood, stone, coins,
workers, daily coin upkeep, power consumed, pollution, required technology,
inputs and outputs. A dash means none. Inputs and outputs use amounts per
level per day. A colon separates a good from its amount. Level one is
the first level. A level-three building is fully upgraded. A hall, a
road and an empty cell never level up.

```buildings
empty . 0 0 0 0 0 0 0 - - -
hall . 0 0 0 0 0 0 0 - - -
road . 1 2 1 0 0 0 0 - - -
house pfhc 6 3 6 0 0 0 0 - - -
farm pfm 5 1 5 2 1 0 0 - water:2 grain:10
well pcm 3 4 6 1 1 0 0 - - water:24
mill ph 6 3 8 1 1 0 0 - grain:6 flour:6
oven phc 3 6 8 2 1 0 1 - flour:5,wood:1 bread:13
pier c 7 2 10 2 1 0 0 - - fish:10
camp f 3 1 5 2 1 0 0 - - wood:8
pit hb 5 3 6 2 1 0 1 - - stone:7
mine hb 7 5 12 3 2 0 2 mining tools:1 ore:8,coal:5
kiln phb 4 7 9 2 1 0 2 masonry stone:3,coal:1 bricks:6
forge phb 6 8 14 2 2 0 3 mining ore:4,coal:2 iron:5
smith pfh 6 5 13 2 2 0 1 mining iron:2,wood:1 tools:4
garden pfm 4 1 6 1 1 0 0 - water:1 herbs:5
clinic phc 8 8 20 2 2 0 0 medicine herbs:3,water:1 tonic:3
weaver pfc 6 3 9 2 1 0 0 weaving fiber:5 cloth:4
flax pfm 4 1 5 1 1 0 0 weaving water:1 fiber:9
depot phc 9 4 9 0 0 0 0 - - -
watch phb 6 8 14 1 2 0 0 guard - -
school pfc 8 5 15 2 2 0 0 - - -
tower ph 8 7 20 2 2 0 1 steam coal:3 -
press ph 7 8 16 2 2 1 1 letters wood:3,cloth:1 books:3
glassworks hcb 5 9 18 2 2 2 2 optics stone:3,coal:1 glass:4
armory phb 7 8 18 2 2 2 1 guard iron:3,wood:1 arms:3
market phc 10 5 12 2 1 0 0 - - -
park pfm 5 3 7 0 1 0 0 - - -
pump pcm 4 6 14 1 1 2 0 steam - water:44
lab phc 8 10 24 3 3 3 0 optics glass:1,books:1 -
inn phc 8 4 11 2 1 0 0 trade bread:2,fish:1 -
guild phc 8 10 24 3 3 2 0 charter cloth:1,tools:1 -
```

Technology columns are name, science cost, coin cost, prerequisite,
required good and its amount, and fame awarded. Each can be learned
once. The initial town knows no technologies.

```technologies
mining 16 9 - wood 3 2
masonry 24 10 mining stone 4 3
weaving 22 9 - fiber 5 2
medicine 30 12 - herbs 6 3
trade 36 15 - cloth 2 4
guard 42 16 mining iron 4 5
steam 56 24 masonry coal 6 5
letters 40 18 weaving cloth 4 4
optics 64 25 steam glass 3 6
irrigation 60 20 masonry tools 4 5
sanitation 54 20 medicine tonic 3 6
charter 82 30 trade books 3 8
navigation 76 26 optics glass 4 7
engineering 96 30 steam bricks 8 9
academy 120 40 letters books 5 12
```

The six policies are named balanced, growth, industry, welfare, defense,
and learning. Each row gives tax per ten residents, daily morale bonus,
defense bonus, production bonus for workshops, science bonus and
immigration bonus.

```policies
balanced 6 0 0 0 0 0
growth 4 1 0 0 0 2
industry 7 -1 0 1 0 0
welfare 3 3 0 0 0 1
defense 7 -1 6 0 0 0
learning 5 0 0 0 3 0
```

Military profiles list name, hit points, attack, armor, range, movement
per turn, initiative and whether to prefer a wounded target. An attack
at distance one still counts as ranged for a unit whose range exceeds
one. Some types also have special abilities described in Combat.

```units
militia 18 6 1 1 2 4 0
shield 30 5 4 1 1 3 0
archer 14 7 0 3 2 6 1
medic 15 4 0 1 2 5 1
scout 13 5 1 1 3 9 1
knight 26 9 3 1 2 7 0
slinger 12 6 0 2 2 5 1
raider 19 7 1 1 2 6 0
brute 32 9 2 1 1 2 0
shaman 16 5 0 3 1 4 1
wolf 11 5 0 1 4 8 1
captain 27 8 3 1 2 7 0
```

## World

The map has twelve rows and twelve columns. Positions are integers
0 through 143. East adds one without wrapping. South adds twelve.
Four-way neighbor order is north, west, east, south. The pseudorandom
stream starts at the seed, with each draw replacing the state by
(state * 48271 + 11) modulo 2147483647 and returning the replacement.
Use two draws per tile for terrain and fertility. Outer tiles of the
map are coast. Inside, a first draw modulo 20 selects plain at 0..7,
forest at 8..11, hill at 12..15, marsh at 16..17 or basalt at 18..19.
The second gives fertility 20 through 90. Moisture starts at 50,
pollution and fire at zero. A tile starts with no building. Roads run
along rows and columns 2, 6 and 9. The hall at 78 replaces a road.

Place the starter buildings from the test model. The model deliberately
sets their terrain to a legal terrain. Every new structure starts at
level one with 100 condition, active and undamaged. Empty tiles have
level and condition zero. A building in flames, disabled, or at less
than 25 condition cannot operate. A functioning road reachable from
the hall is part of the road network. The hall itself is part of the
network. Other buildings must touch the network. Recalculate route
distances after terrain changes. An active building disconnected from
the hall gives no service.

The first turn is day one. Use seasons of fifteen days in the order
spring, summer, autumn and winter. The weather can be mild, rain, dry,
storm, frost or fog. An override affects the next day only. Weather
and disasters consume a fixed daily draw budget, even on quiet days.
The day's phases follow in order.

1. Advance the calendar and choose weather. Update moisture, soil and
   pollution from the old map. Spread fires simultaneously and apply
   weather damage. Resolve the scheduled random event every fifth day.
2. The optional governor chooses a policy, repairs, researches, buys,
   sells, builds or improves. Rebuild the road network. Count housing,
   storage, defense, health, parks, markets and other services.
3. Schedule production by priority, network distance and position.
   Staff every eligible site in that order. A site only operates if it
   can pay its upkeep, find workers, draw power and consume its inputs.
   Outputs are available immediately to later sites. Tower plants add
   power to the grid. Produce, account for site wear and award science.
4. Residents consume water, food, fuel, remedies and clothing. Assess
   tax, health and happiness. Apply migration and deaths. Record unmet
   demand. Resolve a posted delivery contract, update market prices,
   spoil perishable goods and enforce storage limits.
5. Every twelfth day, defend the road to town in an expedition. Resolve
   milestones. Record the end-of-day report. The governor, if enabled,
   keeps playing on the same island until the campaign ends. Even a
   depopulated town runs through its final day.

All coefficients, payment rules and data dependencies for these steps
are in the executable specification. If a step uses a beginning-of-phase
snapshot it does not observe writes from later tiles in the same step.
Weather, disasters and fires affect non-hall cells only. The hall cannot
be removed, switched off or upgraded.

## Combat

Fight on an eight by six board with four neighbors in map order. Side
zero belongs to the town. Units have stable identifiers determined by
spawn order, even when defeated. Combat uses local randomness derived
from the battle key. Pick terrain, rosters and modifiers using the
executable specification. Earlier initiative goes first, breaking ties
by the smaller identifier. Ignore defeated units. Stop after twelve
rounds or when a side has no survivors. A tie favors the attackers.

Resolve poison and regeneration before movement. A medic may use its
action to heal. Other units scan for an enemy within Manhattan attack
range. If no target is available, advance toward an attack position by
the shortest four-way walk around other units and blocked terrain.
Prefer earlier neighbor order at equal distance. Moving does not use
up the attack. A ranged weapon cannot shoot through a blocked square
when the shot lies entirely in one row or column. Apply damage after
armor, terrain, critical hits and character-specific effects. The
final combat summary includes an action checksum, so changing path or
combat order changes the result.

## Scenario commands

Numbers after a command are examples. Arguments named with a word take
that word or any valid value from its table. The reference command
dispatcher specifies error precedence, limits and the exact reports.
All successful mutations return `ok` unless a report is specified.

- `new 97`, `auto on`, `auto off`, `policy industry`, `weather rain`,
  `step 7`, `preview 7`. New resets the entire session. Preview reports
  the future status without changing the island.
- `build 52 house`, `improve 52`, `repair 52`, `remove 52`, `toggle 52`,
  `priority 52 4`, `quote 52 house`, `site house`, `route 52`.
  Quote, site and route only report information.
- `buy grain 5`, `sell books 1`, `learn mining`, `grant wood 32`,
  `fund 200`, `study 100`, `order bread 4 6`, `cancel`. Grant, fund
  and study are scenario tools. A delivery order names the good,
  quantity and days until expiry.
- `terrain 52 forest`, `ignite 52`, `damage 52 50`, `storm 52 2`.
  Terrain editing requires an empty cell. Storm damages a diamond of
  the given radius centered at the given tile.
- `save`, `restore`. One in-memory checkpoint per island. Restore can
  be repeated. Preview never changes the checkpoint. Checkpoints include
  generator state, town history and counters.
- `status`, `digest`, `score`, `map`, `cell 52`, `stock wood`,
  `book`, `tech`, `sites`, `services`, `goals`, `prices`, `labor`,
  `history 3`, `trend 7`, `inspect oven`, `risk 52`. Reports do not
  change the simulation. Map prints twelve lines. History covers the
  requested number of most recent daily summaries in chronological order.
- `battle 17 5` runs a separate tactical simulation with key 17 and
  strength 5. `raid 17` applies an expedition to the actual town.
  `battle` is a query, `raid` changes the campaign.

## Correctness

Run `python3 run_tests.py BINARY ...`. This checks fixed answers as well
as deterministic scenarios computed by the independent sequential
reference. Benchmark checks include a campaign reset. Console checks
exercise the economy, routing, tactical simulation, hazards, checkpoints
and the handling of bad input. The ordinary Rust implementation must use
the same algorithms. Expert Rust may specialize the board, search and
scheduling algorithms, but it must also implement every command.

## Planning and commerce

A merchant caravan visits every tenth day before the expedition. A
governor sends one shipment, capacity 24 plus two units per working pier
level. The optimizer considers all twenty goods in catalogue order and
protects the reserve. Its bounded knapsack maximizes net cash within
the hold. At equal cash prefer fewer copies of the last good, then
the preceding one and so on. All merchants collect the same handling
fee per voyage. Sending nothing costs nothing.

- `offer 12 24` previews a shipment to port key 12 of capacity 24.
  `export 12 24` sends that cargo. Port keys are 1 through 100,000. Hold
  sizes are 1 through 120. `port 12` lists the quotes in catalogue order.
- `path 12 53` finds the least-cost overland footpath, with road and
  terrain costs, using Dijkstra search and earlier cell index on ties.
  Waterlogged marsh, burning buildings and ruined sites are impassable.
  This is different from a delivery route on the road network.
- `bridges` reports critical roads by temporarily removing each link
  and measuring loss of reachable services. `district 52 3` examines
  a neighborhood by Manhattan radius. `zone house 5` lists the first
  five recommended sites ranked by site score and position.
- `supply bread 20` works backwards from desired output through
  production chains. Consume existing inventories first. Use the first
  recipe producing an item. Break cycles by procuring the missing input
  at market price. The estimate ignores locks and special bonuses.
  `plan steam` lists missing prerequisites in research order, with
  science and money costs and required materials.
- `drill 42 8` runs eight independent battles at current strength,
  beginning at key 42. `prospect 5` compares a five-day projection
  under each policy with the governor disabled. It makes no changes.
- `begin`, `commit` and `rollback` group scenario edits. A failed command
  inside a transaction still does nothing and leaves the transaction open.
  Save, restore, new and nested begin are unavailable in a transaction.
  Successful simulation steps are edits too.

The maximum manual stock grant, cash grant or science grant is 1,000,000
per command. Even the upper limits fit signed 64-bit arithmetic for
normal campaign play. The supplied scripts keep all intermediate values
in signed 64-bit range. Each decision and tie break is deterministic.
