// Pick a courier for each order, then settle delivery fees by district.
function tariff(percent) {
    return function(amount, rush) {
        let gross = amount + (rush ? 15 : 0);
        return gross - (gross * percent / 100);
    };
}

function courier(id, speed) {
    return {
        id: id, speed: speed, clock: 0, tip: 0,
        cost: function(job) {
            return this.clock + (job.distance * 24 / this.speed);
        },
        deliver: function(job) {
            this.clock = this.cost(job) + job.units;
            this.tip += job.rush ? 3 : 1;
        }
    };
}

let riders = [];
for (let k = 0; k < 4; k++) {
    riders.push(courier(k, 8 + ((seed + 7 * k) % 9)));
}
let state = seed;
function draw(n) {
    state = (state * 48271 + 11) % 2147483647;
    return state % n;
}

let jobs = [];
const zones = "east,west,hill,dock,north".split(",");
let schedule = tariff(round % 17);
for (let i = 0; i < 16; i++) {
    let zone = zones[draw(zones.length)];
    let distance = 1 + draw(25);
    let units = 1 + draw(8);
    let rush = draw(5) < 2;
    let price = schedule(distance * 3 + units * 4, rush);
    jobs.push({zone:zone, distance:distance, units:units,
               rush:rush, price:price, index:i});
}
jobs.sort(function(a, b) {
    if (a.rush !== b.rush) return a.rush ? -1 : 1;
    return b.units - a.units;
});

let fees = {};
let trace = round;
for (let job of jobs) {
    let best = riders[0];
    for (let rider of riders) {
        if (rider.cost(job) < best.cost(job)) best = rider;
    }
    best.deliver(job);
    fees[job.zone] = (fees[job.zone] || 0) + job.price;
    trace = (trace * 131 + best.id * 31 + job.index) % 1000000007;
}
let arrivals = riders.map(function(r) { return r.clock; });
let last = arrivals.reduce(function(x, y) { return Math.max(x, y); }, 0);
let tips = riders.reduce(function(n, r) { return n + r.tip; }, 0);
let rush = jobs.filter(function(job) { return job.rush; });
let total = 0;
for (let key of Object.keys(fees)) {
    total += fees[key];
    trace = (trace * 131 + fees[key] * key.length) % 1000000007;
}
print(total, tips, last, rush.length, trace);
