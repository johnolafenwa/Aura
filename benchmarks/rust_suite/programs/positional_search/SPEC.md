# Positional Search

Index a changing archive of articles. Search title and body positions,
combine matches, rank results and inspect the evidence for each hit.
Each revision survives publication, even if its document was removed.

    positional_search N DIR
    positional_search script FILE DIR

The existing directory holds an index. The benchmark starts from scratch.
A script opens the last published index, starting empty if absent. Changes
stay in memory until PUBLISH. Read one command per line. Ignore empty
lines and lines starting with #. Write one reply line per command.
For example, run the following script.

    ADD 2023 news Red Fox|A red fox ran.
    FIND rank 0 5 red AND "red fox"
    PUBLISH

It prints the following lines.

    ok 1:1
    1:24
    ok 1

All code, fixtures and generated articles are original work for this
repository under MIT. Only the standard library is needed. Use signed
64-bit integers and floor division. All ordinals and offsets are zero
based except document IDs, revisions and generations, which start at 1.

## Input And Replies

ASCII input uses a single space between arguments. No quoting outside
query expressions. A word has 1 through 32 ASCII alphanumeric characters.
Fold letters in words to lowercase, except command names, Boolean
operators, field names and other keywords, which are case sensitive.
All numeric arguments are decimal 0 through 1000000, without leading
zeroes except 0. A year must be 1000 through 9999. A result limit is
1 through 100. Multiple rows use semicolons. An empty list is a dash.
Within rows use colons unless specified. A comma separates list members
within a row. Use a dash for an empty inner list as well.

Errors use one of these exact replies. No changes take effect on error.
Tests never depend on precedence among independent errors.

- error syntax for an unknown command, bad argument count, keyword or
  value, including out-of-range numbers and malformed article text.
- error missing for a document or revision that never existed.
- error stale if the supplied current revision differs from the actual one.
- error removed when a live document is required but the article is deleted.
- error query for a malformed query, including a missing expression after
  otherwise valid arguments.
- error absent if a requested saved search does not exist.
- error exists if a saved search name is in use.
- error empty if REVERT has no published index to open.

Inputs have at most 100000 inserted articles, 100000 total updates,
10000 distinct words, 1000 saved searches and 1000000 commands. Queries
have at most 64 atoms and nesting depth 16. All lines fit in 64 KiB.
Exit nonzero on file or invocation errors, including invalid indexes.

## Documents

Each document has a year, a single category word, a title and a body.
Write title and body verbatim, separated by exactly one vertical bar.
Both fields use printable ASCII other than vertical bar, with no leading,
trailing or repeated spaces. Each has 1 to 256 tokens. A token is a
maximal run of letters and digits, at most 32 characters. Punctuation
including hyphens and underscores separates tokens. Keep original text
and zero-based half-open character intervals. Normalize each token as
a word for indexing. Positions restart at zero in each field.

    ADD year category title|body
    EDIT id rev year category title|body
    REMOVE id rev
    RESTORE id rev sourceRev
    GET id
    READ id revision
    HISTORY id
    DIFF id revision revision
    TOKENS id title|body

ADD assigns the next never-used ID and starts at revision 1. EDIT and
REMOVE require a live document. EDIT replaces all fields. REMOVE keeps
the data and sets a tombstone. RESTORE copies the specified revision,
including its tombstone, onto the current document whether live or
removed. Every successful change appends a revision, even for identical
content. All four changes reply "ok ID:REV" with the new revision.

GET requires a live document. READ includes removed records. Both
return "ID:REV:LIVE:YEAR:CATEGORY TITLE|BODY". LIVE is 1 or 0.
HISTORY lists every version, oldest first as REV:LIVE:YEAR:CATEGORY.
DIFF compares the term frequencies of the two revisions in argument
order. Count title and body together. A removed version contributes an
empty bag. Return WORD:OLD:NEW for changed counts only in ASCII word
order. TOKENS requires a live record and lists the field's positions as
POSITION:WORD:START:END.

## Index And Publication

    STATS
    CHECK
    PUBLISH
    REVERT
    POSTINGS word
    TERMS prefix limit
    SPELL word distance limit
    FREQ limit
    DUPLICATES

STATS returns "generation=G ids=I live=N versions=V words=W tokens=T".
Count all revisions in V. W counts distinct live terms. T counts every
live token, including title tokens. CHECK validates document IDs and
revision chains, both directions of the position index, total counts
and saved queries. Reply ok, or error invariant if inconsistent.

PUBLISH writes a complete snapshot to a temporary file in DIR then
renames it to index.txt. Increment the generation and return "ok G".
REVERT reloads that file and replies "ok G". Discard all uncommitted
changes, including new IDs. The canonical file contains the following
lines in order, each terminated by LF.

    ARCHIVE 1 G
    D ID REV LIVE YEAR CATEGORY TITLE|BODY
    S NAME QUERY
    P WORD ID TITLEPOSITIONS BODYPOSITIONS
    END DCOUNT SCOUNT PCOUNT HASH

The D section contains every revision in ID then revision order. S
contains saved searches in name order with the query bytes as submitted.
P contains postings for every live term in ASCII order and then ID order.
Each posting contains the comma-separated positions in ascending order
for each field or a dash if absent. A posting must have at least one
position. Counts are numbers of rows of each kind. Hash all bytes
before END, including LF, starting at 17 and setting
H = (H * 131 + byte) mod 1000000007. Validate the file structure, counts,
hash, queries, article histories and all posting data on open. Never
silently repair or ignore damaged data. A new benchmark replaces the
old index without reading it.

POSTINGS lists ID:TITLEPOSITIONS:BODYPOSITIONS in ID order for one term.
TERMS lists words starting with prefix, or all for a dash. Use ASCII
order, up to limit. Each row is WORD:DF:TF where DF is the number of
live documents with this word and TF the total occurrence count. FREQ
returns those rows ordered by descending TF then word ascending.
SPELL uses ordinary Levenshtein distance on normalized words, maximum
distance 0 through 3. Return WORD:DISTANCE:DF for eligible terms in
increasing distance, decreasing DF then word order. DUPLICATES groups
identical normalized token sequences, keeping title and body separate,
ignoring metadata. List only groups of size at least two. Use ascending
comma-separated IDs and order groups by their first ID.

## Queries

Operators and parentheses are separate words, as shown below. A quoted
phrase, including any field prefix and modifiers, is a single atom. Use
single spaces inside phrases too.

    ( title:"red fox"~1^2 OR body:fo? ) AND NOT category:sport
    year:2015..2024 AND ( harbo* OR island~2 )

Use parentheses, prefix NOT, infix AND and infix OR. NOT binds most
tightly, followed by AND then OR. Allow repeated NOT. Require an explicit
operator between operands. There are no implicit terms or stop words.

- A word matches its exact normalized spelling in either field.
  Prefix title: or body: to restrict a text atom to that field.
- A pattern uses ? for any single character and * for zero or more.
  Match an entire normalized word. Patterns have 1 through 32 word or
  wildcard characters. A lone unqualified * instead matches every live
  article as a filter with no score or evidence.
- A literal word followed by ~N matches each word within edit distance
  N, from 0 through 2. No wildcard or phrase nesting.
- A phrase is 1 to 8 literal words enclosed in double quotes. An optional
  ~N after the closing quote allows 0 through 8 extra intervening tokens
  in total. Default zero. For every occurrence of the first word in one
  field, choose the earliest strictly later position for each successive
  word in the same field. Record one match from first through last if the
  total gaps fit. Overlaps count.
- Text atoms may end with ^N for weight 1 through 9, default 1. Put the
  weight after any tilde modifier. No modifiers on filters.
- category:WORD matches a normalized category. year:YYYY or
  year:YYYY..YYYY matches an inclusive year or ascending range, with
  equal endpoints allowed. Both are filters.

A match has a score and a list of field spans, each an inclusive pair
of token positions. A word occurrence has both endpoints equal. A term
matching A title occurrences and B body occurrences scores
(3*A + B) * (1 + N // DF) * weight. N is the live article count.
DF counts documents with at least one occurrence after field restriction.
A glob or fuzzy expansion adds the scores of the individual matching
terms independently, preserving every span. A phrase uses this same
formula with A, B and DF based on phrase matches, then multiplies by
the number of phrase words. Filters contribute zero and no spans.

NOT complements the matched IDs within the live set, dropping all scores
and spans. AND intersects IDs, OR unions IDs. Add both matching children's
scores and concatenate matching spans, even for repeated atoms. Nonmatching
branches contribute nothing. For displaying evidence sort by field
title then body, then start and end. Preserve duplicates unless stated.

## Results

    FIND order skip limit query
    COUNT query
    FACET field limit query
    EXPLAIN id query
    MARK id query
    SNIP id width query
    CONCORDANCE field word radius limit
    RELATED id limit
    PAIRS field limit query

FIND returns ID:SCORE rows after sorting then dropping skip rows and
taking up to limit. Valid orders are rank by decreasing score, id by
increasing ID, newest by decreasing year then decreasing score and oldest
by increasing year then decreasing score. Final ties always use ascending
ID. COUNT returns "hits=N score=S" with total score across all hits.
FACET accepts category or year. Group hits and return VALUE:COUNT:SUM
ordered by decreasing count, then decreasing sum then ascending value,
up to limit. SUM is the group's total score.

EXPLAIN, MARK and SNIP require a live ID and return none if it does not
match. EXPLAIN returns "score=S spans=LIST", using comma-separated
tSTART-END or bSTART-END values in display order. MARK returns TITLE|BODY
with matched spans enclosed in square brackets. Merge overlapping spans
including shared endpoints, but do not merge merely adjacent ones. Keep
all intervening punctuation, whitespace and case intact.

SNIP width is 1 to 32 tokens. Consider windows of exactly width tokens or
the whole field if shorter. Evaluate each field separately. Prefer more
fully contained match spans, then more distinct positions covered by
those fully contained spans, then title over body and earlier starts.
Include duplicate spans when counting. Discard partial matches. Show
the original text between the first token's start and last token's end,
marked as for MARK. Reply "FIELD:START:END TEXT" with inclusive token
bounds, field title or body. A filter-only match still yields a window.

CONCORDANCE takes title, body or any. For each occurrence of word, take
up to radius 0 through 8 tokens before and after within the same field.
Return ID:FIELD:POSITION:LEFT:RIGHT, up to limit, in ID order, title
before body and position order. Use field t or b. Context sides are
comma-separated normalized words in reading order.

RELATED compares one live document with every other live document. For
each shared distinct word add min(TF1,TF2) * (1 + N // DF), counting
both fields equally. Return positive ID:SCORE rows in rank order, up to
limit. PAIRS takes title, body or any and counts adjacent ordered word
pairs across all hits within the chosen fields. Never cross fields.
Return FIRST:SECOND:COUNT by decreasing count then first and second
ASCII ascending, up to limit.

## Saved Searches

    SAVE name query
    DROP name
    SAVED
    RUN name order skip limit
    ALERTS id

Names are normalized words. SAVE validates the full query but stores its
original spelling. Names must be unique. DROP removes one. Both reply
ok. SAVED lists NAME:QUERY in name order. RUN is FIND on the current
archive with the saved expression. ALERTS lists NAME:SCORE in name order
for saved searches matching the live document ID.

## Revision Analysis

    ALIGN id first second field
    CHURN id
    TIMELINE from to query
    COMPARE left right limit
    OVERLAP

ALIGN compares normalized token sequences of two revisions in title or
body. A tombstone has no tokens. Return an edit script transforming the
first sequence to the second, with one row per token operation. Use =WORD
for a retained token, -WORD for a deletion and +WORD for an insertion.
Minimize insertions plus deletions by computing longest common subsequence
lengths on suffix pairs. Walk forward from the start. Keep equal words.
At unequal words prefer deleting from the first sequence whenever that
preserves the longest possible remaining match, otherwise insert.

CHURN compares each revision with its predecessor, starting with a
virtual empty version before revision 1. List REV:KEPT:DELETED:INSERTED
in revision order, summing both field alignments.

TIMELINE takes two inclusive years in ascending order. List each year
with one or more live documents in the interval, in year order. Rows
are YEAR:TOTAL:HITS:SCORE:BEST. TOTAL is live articles that year. HITS
and SCORE are hit count and sum of scores that year. BEST is the highest
scoring matching ID in that year, favoring smaller IDs on ties. Use 0
for BEST if there is no match.

COMPARE takes two saved search names. Count occurrences of each term
in the matching articles on each side, including both fields. List
WORD:LEFT:RIGHT:DELTA for unequal counts, with DELTA = LEFT - RIGHT,
ordered by decreasing absolute delta then ascending word. Apply limit.
OVERLAP lists every distinct pair of saved searches whose hit sets
intersect. Return LEFT:RIGHT:BOTH:EITHER in ascending lexical pair order
with LEFT < RIGHT. BOTH and EITHER count articles matching both searches
or at least one, respectively.

## Vocabulary Graph

    NEIGHBORS id threshold limit
    CHAIN source target threshold
    CLUSTERS threshold
    COMMON source target limit

The vertices are live IDs. Weight a pair by the number of distinct words
in common across title and body together. Include an undirected edge
for weights at least threshold, from 1 to 512. NEIGHBORS lists ID:WEIGHT
for adjacent vertices by decreasing weight then increasing ID, up to
limit. CHAIN lists the comma-separated IDs of the shortest path between
two live articles including endpoints, or a dash if disconnected. Break
ties by the lexicographically smallest sequence of numeric IDs. CLUSTERS
lists all connected components including singletons. Each component is a
comma-separated ascending list of IDs. Order components by minimum ID.
COMMON lists WORD:SOURCE:TARGET for distinct shared words, with total
occurrence counts in the two live articles. Order by decreasing minimum
of both counts then ascending word and apply limit. Source and target
can be the same article.

## Context Analysis

    NEAR field left right gap limit
    ASSOCIATES field word radius limit
    NGRAM field length limit query
    PASSAGES id limit query

Field may be title, body or any. NEAR finds ordered pairs of exact
words separated by 0 through gap intervening tokens in the same field.
Gap is 0 through 32. Include every pair of positions, even when left
and right are equal. Return ID:FIELD:LEFTPOS:RIGHTPOS in ascending ID,
title before body, ascending left then right position order. Use t and b
for FIELD. Apply limit.

ASSOCIATES uses radius 1 through 8. Count all distinct token positions
within radius on either side of each occurrence of word, separately per
occurrence. A position can contribute to several centers. Exclude the
center position itself. List WORD:BEFORE:AFTER:DOCS for neighbors, where
DOCS counts distinct contributing documents. Sort by decreasing total
frequency, decreasing DOCS then ascending word and apply limit.

NGRAM counts contiguous sequences of length 1 through 5 within the
selected fields of hits. Count overlapping sequences. List
WORDS:COUNT:DOCS with WORDS joined by commas and DOCS counting distinct
articles. Order by decreasing count then ascending token sequence and
apply limit. Compare each normalized word separately in ASCII order.

PASSAGES splits the body into sentences. Break between two successive
tokens if their intervening characters contain a period, exclamation
mark or question mark. Keep sentences with at least one fully contained
body match. Score them by the number of fully contained spans, then by
their distinct covered positions, as for SNIP. Return
START:END:COUNT:COVERED with inclusive token bounds. Prefer higher count,
higher coverage and then earlier sentences. Apply limit. Return a dash
if there is no eligible passage.

## Benchmark

Start seed 73. Each draw first replaces the seed with
(seed * 48271) mod 2147483647, then returns it. For each i from 1 to N,
make an ADD command as follows. Decimal substitutions have no padding.

- Draw once for year 2000 + draw mod 25 and once for category c followed
  by draw mod 5. Start title with "Field notes" and body with "Old road".
- Append four words to the title, then 20 to the body. Each word is w
  followed by draw mod 128, drawing once per word. Use one space between
  words in a field.

Then REMOVE each ID divisible by 11 at revision 1, ascending. EDIT each ID
divisible by 13 but not 11 at revision 1, ascending, with the following
replacement, substituting i mod 128 for X.

    2024 c1 Field update wX|New road old road wX

Execute these commands, sending all commands through the same API as a
script. Include successful writes and publication replies in the checksum.

    SAVE roads "old road"
    SAVE recent year:2020..2024 AND category:c1
    PUBLISH
    REVERT
    CHECK
    STATS

For j from 0 through N // 16 inclusive, draw twice to obtain A then B,
each draw mod 128. Substitute their unpadded decimal values below.

    FIND rank 0 5 wA AND wB
    FIND newest 0 3 title:wA OR body:wB
    COUNT "old road" AND wA
    FACET category 3 wB
    FIND id 0 4 wA AND NOT category:c2

Print one line, where T counts all commands, M is total matching
documents in COUNT replies only, and H hashes all reply lines including
their terminating LF by the snapshot hash rule, again starting at 17.

    positional_search documents=N requests=T matches=M checksum=H

Use N from 1 through 100000. Ordinary implementations keep articles and
their revisions in ID order, a term dictionary with positional postings
by document ID, and forward token vectors with offsets. Update postings
incrementally, including removing stale positions. Parse Boolean queries
to a tree or postfix form, combine sets of matching document IDs and
use postings to evaluate phrases. Sort results before paging. Reconstruct
the expected postings from article data when validating a published
index. Expert implementations may use different algorithms.
