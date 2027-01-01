"""Scores of Rust comparison suite reports: one row for each area, not one median.

Also merges the reports of a run that was split over several machines.
"""
import statistics


def rust_samples(record, variant):
    """The Rust times to beat. Expert Rust is the faster of the two versions."""
    samples = record['samples_s']
    if variant == 'expert' and 'expert' in samples:
        return min(samples['ordinary'], samples['expert'], key=statistics.median)
    return samples['ordinary']


def ratio(record, variant):
    return (statistics.median(record['samples_s']['aura'])
            / statistics.median(rust_samples(record, variant)))


def growth(record):
    """How much faster Aura's time grows than Rust's when the work is four times as large."""
    small, medium = record['small_samples_s'], record['samples_s']

    def factor(version):
        return statistics.median(medium[version]) / statistics.median(small[version])

    return factor('aura') / factor('ordinary')


def tool_ratio(record):
    """Aura's time for the work itself over that of the tool people use, or None."""
    if not record.get('tool_samples_s'):
        return None
    work = record['work_s']
    return statistics.median(work['aura']) / statistics.median(work['tool'])


def memory_ratio(record):
    peaks = record['peak_bytes']
    if not peaks.get('aura') or not peaks.get('ordinary'):
        return None
    return peaks['aura'] / peaks['ordinary']


def latency_ratio(record):
    """Aura's 99th percentile response time over ordinary Rust's, or None."""
    rows = record['latency_us']
    if 'aura' not in rows or 'ordinary' not in rows:
        return None
    aura, rust = (statistics.median(row[1] for row in rows[version])
                  for version in ('aura', 'ordinary'))
    return aura / rust if rust else None


def slowest_tenth(records, variant='ordinary'):
    """The names in the slowest 10%, slowest first. At least one."""
    timed = {name: ratio(record, variant) for name, record in records.items()
             if 'ordinary' in record['samples_s']}
    order = sorted(timed, key=lambda name: (-timed[name], name))
    return order[:max(1, len(order) // 10)] if order else []


def score(records):
    """The numbers of one group of programs."""
    def middle(values):
        values = [value for value in values if value is not None]
        return statistics.median(values) if values else None

    timed = [record for record in records.values() if 'ordinary' in record['samples_s']]
    slowest = slowest_tenth(records)
    return {
        'programs': len(records),
        'ordinary': middle(ratio(record, 'ordinary') for record in timed),
        'expert': middle(ratio(record, 'expert') for record in timed
                         if 'expert' in record['samples_s']),
        # Every program in the slowest tenth is at least this far behind.
        'slowest_tenth': ratio(records[slowest[-1]], 'ordinary') if slowest else None,
        'memory': middle(map(memory_ratio, records.values())),
        'p99': middle(map(latency_ratio, records.values())),
        'tool': middle(map(tool_ratio, records.values())),
    }


def scores(records):
    """{row name: score}: everything, each field, then each category of a field."""
    rows = {'all': score(records)}
    fields = {}
    for name, record in records.items():
        fields.setdefault(record['field'], {})[name] = record
    for field, members in sorted(fields.items()):
        rows[field] = score(members)
        categories = {}
        for name, record in members.items():
            categories.setdefault(record['category'], {})[name] = record
        for category, inside in sorted(categories.items()):
            rows[f'{field}: {category}'] = score(inside)
    return rows


def markdown(report, before=None):
    """The scores as Markdown. `before` is an older report to compare with."""
    def show(value):
        return '' if value is None else f'{value:.2f}x' if value < 100 else f'{value:,.0f}x'

    records = report['programs']
    lines = ['Each number is Aura\'s median over the other\'s, so below 1 favors Aura.', '',
             '| Area | Programs | Ordinary Rust | Expert Rust | Slowest 10% | Memory '
             '| p99 response | Usual tool |', '| --- |' + ' ---: |' * 7]
    for name, row in scores(records).items():
        cells = [show(row[key]) for key in
                 ('ordinary', 'expert', 'slowest_tenth', 'memory', 'p99', 'tool')]
        lines.append(f'| {name} | {row["programs"]} | ' + ' | '.join(cells) + ' |')
    lines += ['', 'The slowest 10%: ' + ', '.join(
        f'`{name}` {show(ratio(records[name], "ordinary"))}' for name in slowest_tenth(records))]
    growing = {name: growth(record) for name, record in records.items()
               if record.get('small_samples_s')}
    growing = {name: value for name, value in growing.items() if value > 1.5}
    if growing:
        lines += ['', 'Aura\'s time grows faster than Rust\'s: ' + ', '.join(
            f'`{name}` {growing[name]:.1f}x' for name in sorted(growing, key=growing.get,
                                                               reverse=True))]
    if report['failures']:
        lines += ['', 'Failed: ' + ', '.join(f'`{name}`' for name in report['failures'])]
    if before:
        lines += ['', *changes(before['programs'], records)]
    return '\n'.join(lines) + '\n'


def changes(old, new, threshold=1.1):
    """Programs whose ratio to ordinary Rust moved by more than the threshold."""
    moved = {}
    for name in sorted(old.keys() & new.keys()):
        if all('ordinary' in side[name]['samples_s'] for side in (old, new)):
            moved[name] = ratio(new[name], 'ordinary') / ratio(old[name], 'ordinary')
    slower = sorted((name for name in moved if moved[name] > threshold),
                    key=moved.get, reverse=True)
    faster = sorted((name for name in moved if moved[name] < 1 / threshold), key=moved.get)
    return [f'{label} than before: ' + (', '.join(
        f'`{name}` {moved[name]:.2f}x' for name in names) or 'none')
        for label, names in (('Slower', slower), ('Faster', faster))]


def merge(reports, expected):
    """One report from the parts of a split run. `expected` are the names it should cover."""
    first = reports[0]
    for key in ('kind', 'group', 'commit', 'compiler_sha256', 'frozen_compilers', 'target_cpu',
                'size', 'schema_version'):
        if any(report[key] != first[key] for report in reports):
            raise ValueError(f'the parts differ in {key}')
    programs, failures = {}, []
    for report in reports:
        names = [*report['programs'], *report['failures']]
        repeated = set(names) & {*programs, *failures}
        if repeated:
            raise ValueError(f'measured twice: {", ".join(sorted(repeated))}')
        programs.update(report['programs'])
        failures += report['failures']
    platforms = {report['platform'] for report in reports}
    return {**first, 'programs': programs, 'failures': sorted(failures),
            # A verdict needs one platform, so a mixed run can never support a claim.
            'platform': platforms.pop() if len(platforms) == 1 else 'mixed',
            'machine': ', '.join(sorted({report['machine'] for report in reports})),
            'started': min(report['started'] for report in reports),
            'dirty': any(report['dirty'] for report in reports),
            'complete': {*programs, *failures} == set(expected)}
