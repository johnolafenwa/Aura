# Session Service

An HTTP equipment rental desk. A client books equipment for members, moves
stock between depots, takes deposits, runs returns and prepares reports.
The benchmark includes the network, storage, restart check and client.

## Running

    session_service <rounds> <dir>
    session_service script <file> <dir>

The directory exists. Benchmark mode starts with an empty store. Script
mode preserves the store across processes. Use one server worker and one
client, one ephemeral listener at 127.0.0.1 and one persistent TCP connection
per invocation. The client sends a request and reads its entire reply
before sending the next. The server closes when the client disconnects.

Script input contains one request per line in the following format.

    POST /login - user=1
    POST /item/add 1 name=tent&rate=20&bond=50
    GET /item 1 item=1

Each line contains method, path, session ID and form, separated by single
spaces. A dash means absent. Skip blank lines and lines starting with #.
Only well-framed script lines are inputs. Write one line for each reply,
status then one space then body, with no extra whitespace.

Use HTTP/1.1, Host localhost, Cookie sid=ID when present, Content-Length
on every message, and form data in the query for GET or the body for POST.
Use application/x-www-form-urlencoded for forms and text/plain for replies.
No chunking or pipelining. Data is ASCII. Time each exchange from before
writing to after reading. For nonempty scripts and benchmarks write one line
to stderr with integer microseconds in sorted order at zero-based indices
count/2, count*99/100 and count-1, rounding indices down.

    latency_us p50=N p99=N max=N

IDs and the logical day are predictable test fixtures. Login simulates an
identity already confirmed upstream. This protocol is only for loopback.

## State And Persistence

The initial day is 0. Members 1, 2 and 3 are admin, amy and ben. Their
balances, limits and points are 0, 10 and 0 respectively. Member 1 alone
is staff. Everyone starts enabled. All other collections start empty.
IDs within each collection are consecutive from 1 and never reused.
Depots 1, 2 and 3 always exist. Money is in whole cents. All division
rounds down. A day changes only through the clock API.

Use in-memory records, indexed directly by dense ID in arrays or maps.
Keep a list of stock records per item. Use simple scans for filters and
reports. Keep an append-only file called events.log. Each successful POST
adds one line before sending the response. Flush each line to the OS.
Do not require a disk sync. Each line contains the script request exactly,
a tab, the reply exactly and LF. Empty forms and absent sessions use the
same dash as scripts. For every restart replay requests in order through
the same business logic and verify every recorded reply. Never log replay
itself. A last fragment without LF is discarded and removed before replay.
A complete invalid event or mismatched reply fails the invocation with
a nonzero exit. Reopen and replay again on normal shutdown. Compare all
recovered business records with the live state and fail on disagreement. Report the
number of replayed entries in benchmark mode. The script input, service
data and workload are original fixtures under MIT.

## Response Rules

All successes are 200 with the body defined below. Failure leaves all
business data, numbering and the log unchanged. The following checks are
ordered. Error names in this specification are literal response bodies.

1. Match a path, then its method. Errors are 404 route and 405 method.
2. Require a live session except for /health and /login. Otherwise return
   401 session. Staff-only operations return 403 staff for other users.
3. Check the exact field set in any order. Wrong, repeated or missing fields,
   empty values, and bad types give 400 form. Fields use key=value separated
   by ampersands. No escaping. The names name, code and note take tokens of
   1 to 32 ASCII letters, digits, dashes, periods or underscores. Other
   values are canonical decimal integers from 0 to 1000000. No leading
   zeroes except the single digit zero. IDs outside existing rows give
   404 with the field name. Numeric business ranges give 422 range.
   Tests of business errors use one error at a time.
4. Members may inspect or act on their own records. Staff may act for any
   member. Violation gives 403 owner. Wrong lifecycle state gives 409 state.
   When a revision is required, a mismatch gives 409 stale. Check ownership
   before state and state before revision. Fields listed as revisions use
   rev. All versioned records start at 1 and each modification increments
   the revision once. No hidden updates to revisions.

In API tables the columns are method, path, fields and reply body. A star
after the method marks staff only. A dash in the fields column means none.
Body placeholders are uppercase. Flags are 1 or 0. Multiple rows are joined
with a semicolon, without spaces. An empty list is a dash. ID order is
ascending unless specified. All listed paths are required.

## Sessions

    GET   /health       -          day=D users=N items=N rentals=N
    POST  /login        user       sid=S until=D
    GET   /me           -          user=U name=NAME until=D
    POST  /refresh      -          sid=S until=D
    POST  /logout       -          ok
    GET   /sessions     user       S:START:UNTIL
    POST  /revoke       sid        ok
    POST  /logout-all   user       revoked=N
    POST* /advance      days       day=D
    GET*  /sessions/all -          S:USER:START:UNTIL

Login to a disabled user gives 403 disabled. A new session is valid
on [day,day+7). Keep at most three live sessions per user, invalidating
the oldest on login if needed. Refresh replaces the calling session with
a new ID. Logout invalidates the caller. Revoke requires ownership and
a live session. Lists include only live sessions. Logout-all invalidates
all live sessions of the specified owner, including the caller if applicable.
Advance accepts 1 to 30 days and leaves expired records addressable but
inactive.

## Members And Ledger

    POST* /user/add     name             user=U
    GET   /user         user             U:NAME:ENABLED:LIMIT:BALANCE:POINTS
    GET*  /users        -                U:NAME:ENABLED:LIMIT:BALANCE:POINTS
    POST  /user/name    user,name        ok
    POST* /user/status  user,enabled     ok
    POST* /user/limit   user,limit       ok
    POST* /credit       user,amount      balance=B
    POST  /withdraw     user,amount      balance=B
    POST  /pay          user,to,amount   balance=B
    POST  /redeem       user,points      balance=B
    GET   /ledger       user             ID:DAY:KIND:SIGNED_AMOUNT:AFTER
    GET   /statement    user,from,until  in=N out=N net=N entries=N

New members follow the initial defaults. Names are unique and case
sensitive. A duplicate gives 409 duplicate. Changing to the existing
name is allowed. Status accepts 0 or 1, forbids disabling the administrator
with 409 admin and revokes sessions on disable. Limit is 1 to 100.
Credit, withdrawal and payment amounts are positive. A payment to the
same member gives 409 self. Disabled users cannot initiate a withdrawal,
payment or redemption, or receive a payment. Staff can credit them.
Insufficient funds or points gives 409 funds or 409 points. Redeem a
positive multiple of ten points for one cent per ten points. Transferring
money adds two entries in debit then credit order. The balance in a
reply is always that of the first user.

Record every money change, including those below, as a separate ledger
row with a global ID. Skip zero amounts. Kinds are credit, withdraw,
send, receive, redeem, book, cancel, extend and return. Statement
sums credits and absolute debits for from <= day < until. Require from
strictly below until for all interval reports.

## Inventory

    POST* /item/add    name,rate,bond       item=I
    GET   /item        item                 I:NAME:RATE:BOND:ACTIVE:REV
    GET   /items       -                    I:NAME:RATE:BOND:ACTIVE:REV
    POST* /item/price  item,rev,rate,bond   rev=V
    POST* /item/status item,rev,active      rev=V
    POST* /stock/add   item,depot,qty       free=N
    POST* /stock/take  item,depot,qty       free=N
    GET   /stock       item                 DEPOT:FREE:HELD:OUT:REPAIR:TRANSIT
    GET   /available   depot                ITEM:FREE:RATE
    GET*  /inventory   -                    free=N held=N out=N repair=N transit=N
    GET*  /movements   item                 ID:DAY:DEPOT:KIND:QTY
    POST* /transfer    item,depot,to,qty    transfer=T
    POST* /receive     transfer             ok
    POST* /recall      transfer             ok
    GET*  /transfers   -                    ID:ITEM:FROM:TO:QTY:STATE

Item names are unique within the catalogue, otherwise 409 duplicate.
Rate is positive. New items are active. Status accepts 0 or 1. Inactive
items cannot be quoted or booked, but existing reservations are honored.
Stock starts at zero. Every stock quantity parameter is 1 to 1000.
Removing more than free stock gives 409 stock. Availability lists active
items with positive free stock. A transfer between distinct depots moves
free units to transit at the source. Same depot gives 409 self. Receive
moves them into free stock at the destination. Recall restores them to
the source. States are sent, received, recalled. Only sent can change.

Log inventory movements with global IDs in request order. Stock additions,
withdrawals, transfers, receipts and recalls each add one positive-quantity
row, kinds add, take, send, receive, recall respectively. The depot is
where free stock changes. Further movements are defined below.

## Promotions

    POST* /promo/add     code,percent,days,uses    promo=P
    POST* /promo/stop    promo                     ok
    GET   /promos        -                         ID:CODE:PERCENT:UNTIL:LEFT
    GET*  /promo         promo                     ID:CODE:PERCENT:UNTIL:LEFT:STOPPED

Unique codes, otherwise 409 duplicate. Percent is 1 to 90, days 1 to
365 and uses positive. Expiration is exclusive, day plus days. Stop an
unstopped promo. List only unstopped, unexpired promos with uses left.
A promo ID of zero in a quote or booking means no discount. Any other
ID must exist and be usable, otherwise 404 promo or 409 promo. Only
a successful booking reduces remaining uses. Never restore a use.

## Rentals

    GET  /quote    user,item,depot,qty,days,promo   rent=R bond=B total=T
    POST /book     user,item,depot,qty,days,promo   rental=K total=T
    GET  /rental   rental                           K:USER:ITEM:DEPOT:QTY:STATE:RENT:BOND:DUE:REV
    GET  /rentals  user                             K:ITEM:QTY:STATE:REV
    POST /cancel   rental,rev                       refund=N
    POST* /collect rental,rev                       due=D
    POST /extend   rental,rev,days                  due=D charge=N
    POST* /return  rental,rev,damaged,lost          refund=N fee=N
    GET  /receipt  rental                           paid=N refund=N retained=N points=N
    GET* /overdue  -                                K:USER:DAYS:FEE

Require enabled user and active item or give 403 disabled or 409 inactive.
Days are 1 to 30. Count held and checked-out units for the member across
all depots. A booking or quote exceeding the member's limit gives 409 limit.
Both require free stock. Apply percent to the gross fee for all units
and days combined, subtracting floor(gross*percent/100). Bond is qty
times the item's bond. Both quote and book report the total including
the bond. Only book checks funds. Debit the total in one book entry.
Capture the current unit rate, unit bond, quantity and number of days.
Move the quantity from free to held and record a hold movement. The
initial state is held, due 0. Reservations have no automatic expiration.

Cancel a held rental for a full refund, kind cancel. Restore free units,
movement cancel and state cancelled. Collect moves held units to out,
movement collect and state out. Due becomes current day plus booked days.
Extend an out rental by 1 to 30 days using the captured rate without a
discount. Debit one extend entry, add it to rent, and increase due.
Extension after the due day gives 409 overdue.

Return an out rental. Damaged plus lost must not exceed quantity. Late
days are max(0,day-due). The fee is capped at the bond and consists of
late days times quantity times captured rate, plus the full unit bond
per lost unit and half the unit bond rounded down per damaged unit.
Refund the rest of the bond, kind return. Award floor(rent/10) points.
Return good units to free, damaged units to repair and discard lost units.
Add movements in good, damage, lost order for nonzero counts. Each
damaged batch opens one ticket. State becomes returned. The receipt
shows paid including extensions and bond, money returned to date,
the difference and points earned by this rental. Overdue lists out
rentals strictly past due with their current capped late fee.

## Repair Desk

    POST* /repair/open   item,depot,qty,note    ticket=T
    GET*  /ticket        ticket                 T:ITEM:DEPOT:QTY:NOTE:STATE:REV
    GET*  /tickets       -                      T:ITEM:QTY:STATE
    POST* /repair/note   ticket,rev,note        rev=V
    POST* /repair/fix    ticket,rev             ok
    POST* /repair/scrap  ticket,rev             ok

Manual open takes free stock into repair, movement repair. A return
automatically uses note damaged and its damage movement suffices.
Tickets are open until fixed or scrapped. A note change, fix or scrap
requires open state. Fix releases stock to free, movement fix. Scrap
removes it from repair, movement scrap. Both close the ticket.

## Lists, Reviews And Reports

    POST /watch          user,item,depot,qty    watch=W
    POST /unwatch        watch                  ok
    GET  /watches        user                   ID:ITEM:DEPOT:QTY:READY
    GET  /alerts         user                   ID:ITEM:DEPOT:FREE
    POST /review         rental,score,note      review=R
    POST /review/edit    review,score,note      ok
    POST /review/remove  review                 ok
    GET  /reviews        item                   ID:USER:SCORE:NOTE
    GET  /ratings        -                      ITEM:COUNT:MEAN100
    GET* /sales          from,until             booked=N returned=N net=N
    GET* /popular        -                      ITEM:UNITS:RENT
    GET* /customers      -                      USER:UNITS:RENT
    GET* /audit          -                      items=N accounts=N rentals=N entries=N
    GET* /depot          depot                  ITEM:FREE:HELD:OUT:REPAIR:TRANSIT
    GET* /aging          -                      current=N week=N older=N
    GET* /daily          from,until             DAY:IN:OUT:COUNT

Watches belong to a user. Allow at most one active watch for each
user, item and depot combination, otherwise 409 duplicate. Unwatch
deactivates an active watch. List active watches. A watch is ready
when its item is active and free >= qty. Alerts lists ready watches
only. Reviews require a returned rental owned by the caller or managed
by staff and are credited to its owner. One review per rental even
if removed, otherwise 409 duplicate. Scores are 1 to 5. Edit and
remove require an active review and ownership. Lists show active
reviews. Ratings count active reviews only and omit unrated items.
MEAN100 is floor(sum(scores)*100/count).

Sales sums debits of kinds book and extend and credits of kinds cancel
and return in the day interval, and their difference. Popular and
customers group returned rentals by item and user respectively. Sum
units and rent, omit zero units, order by units descending then ID
ascending. Audit checks balances against ledger totals, the three
nonfree stock categories held, out and repair against outstanding
records, and transit against sent transfers. Return 500 invariant on
inconsistency. Report counts of catalogue items, users, rentals and
ledger entries. Depot includes all items. Aging counts out units
by days late, zero, one through seven, or more than seven. Daily
groups all ledger transactions by day, with credits, absolute debits
and entry counts, omitting empty days.

## Staff Reports

    GET* /schema table                                FIELD.FIELD...
    GET* /report table,where,select,group,order,skip,take ROW;ROW...

Staff can inspect any numeric table below. Read each table in ID order,
including revoked, closed or inactive records. Schema returns the exact
field names in the given order, joined with periods. Stock has one row
per item and depot, even for empty locations, ordered by item then depot.

    users      id enabled limit balance points
    sessions   id user start until revoked live
    ledger     id user day amount after
    items      id rate bond active rev
    stock      item depot free held out repair transit total
    movements  id day item depot qty
    transfers  id item source destination qty state
    promos     id percent until remaining stopped available
    rentals    id user item depot qty state rent bond due rev rate days refund points paid retained late
    tickets    id item depot qty state rev
    watches    id user item depot qty active ready
    reviews    id rental item user score active

Flags are 0 or 1. Total includes all five stock categories. Live and
available follow the session and promotion validity rules. Ready means
the watch is active, its item is active and free stock meets the quantity.
Paid and retained follow the receipt. Late is days overdue for out loans
and zero otherwise. State codes start at 1 in each list.

- Transfers use sent, received, recalled.
- Rentals use held, out, returned, cancelled.
- Tickets use open, fixed, scrapped.

Here is a report of the two highest net cash flows by member for day 0.

    GET /report 1 table=ledger&where=day.eq.0&select=user.sum-amount&group=user&order=2.desc&skip=0&take=2

The five text fields are tokens with the same length and alphabet as
name. All report keywords are case sensitive. An unknown table gives
404 table. Invalid expressions or column names give 400 query, even on
an empty table. Skip is a row count. Take must be 1 through 100.

1. Filter input rows by where. Use all or one or two conditions joined
   by underscores. Conditions are FIELD.OP.N, with a canonical decimal
   N from 0 through 1000000 and OP one of eq, ne, lt, le, gt or ge.
   Both conditions must hold. Compare signed values.
2. Use group=none to select individual rows. Select is all for every
   column or a period-separated list of field names. Preserve order
   and allow repeated fields.
3. Alternatively, group by one or more distinct field names separated
   by periods, or use group=all for a single group. Groups appear in
   order of first occurrence. No rows means no groups. Select is a
   period-separated list of expressions. Each is a grouping field,
   count, or OP-FIELD. Operations are sum, min, max, first and last.
   First and last refer to the original filtered order. All arithmetic
   fits signed 64-bit integers on the inputs.
4. Order=none preserves order. Otherwise give one or two sort terms
   joined by underscores. Terms are N.asc or N.desc with a canonical
   one-based column number in the selected output. Sort numerically
   by the terms in sequence, keeping original order for ties.
5. Drop skip rows then return up to take rows as colon-separated
   integers. Normal list formatting applies.

## Benchmark

Start with the following four requests.

    POST /login - user=1
    POST /login - user=2
    POST /login - user=3
    POST /promo/add 1 code=bulk&percent=20&days=5&uses=1000000

Start seed at 73. For round I from 1 through n advance once by
seed = seed * 48271 mod 2147483647. Set U = 2 + seed mod 2,
A = 10 + seed mod 91, Q = 1 + seed mod 3, D = 1 + seed mod 7,
P = I mod 2. Write the decimal values without leading zeroes.
Send the following requests in order. Session U belongs to user U.

    POST /credit 1 user=U&amount=5000
    POST /item/add 1 name=toolI&rate=A&bond=40
    POST /stock/add 1 item=I&depot=1&qty=10
    GET /quote U user=U&item=I&depot=1&qty=Q&days=D&promo=P
    POST /book U user=U&item=I&depot=1&qty=Q&days=D&promo=P
    GET /rental U rental=I
    POST /collect 1 rental=I&rev=1
    POST /cancel U rental=I&rev=2
    POST /extend U rental=I&rev=2&days=1
    POST /return 1 rental=I&rev=3&damaged=1&lost=0
    POST /repair/fix 1 ticket=I&rev=1
    POST /transfer 1 item=I&depot=1&to=2&qty=2
    POST /receive 1 transfer=I
    POST /review U rental=I&score=D&note=good
    GET /stock U item=I
    GET /receipt U rental=I

The cancel fails because collection has already occurred. Scores over
five fail as well. Finish with these requests.

    GET /audit 1 -
    GET /inventory 1 -
    GET /sales 1 from=0&until=1
    GET /user 2 user=2
    GET /user 3 user=3
    POST /logout 2 -
    GET /me 2 -

Print one line with the request count, status sum, sum of response
body lengths, number of committed log lines after replay and digest.

    session_service requests=N statuses=S bytes=B events=E checksum=C

Start checksum at 0. For each byte b of each script-style reply line,
including its LF, set checksum = (checksum * 131 + b) mod 1000000007.
Use n between 1 and 100000. Scripts and benchmarks stay under one
million IDs per collection except the ledger and movements. Those
internal IDs may exceed one million.
