"""Python's tarfile writing and reading the same WebDataset shards."""
import io
import json
import sys
import tarfile
import time

SHARD_SAMPLES = 500
CLASSES = 100
NOUNS = ['cat', 'harbour', 'bicycle', 'tree', 'bridge', 'teapot', 'mountain', 'violin']
PLACES = ['at night', 'in the snow', 'by a river', 'on a table', 'in fog', 'under a "sale" sign']


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_sample(number, rng):
    noun = NOUNS[next(rng) % 8]
    place = PLACES[next(rng) % 6]
    height = 16 + next(rng) % 40
    width = 16 + next(rng) % 40
    image = bytes(next(rng) >> 9 & 255 for _ in range(height * width * 3))
    metadata = {'caption': f'a {noun} {place}', 'height': height, 'width': width}
    return f'{number:09d}', image, metadata, next(rng) % CLASSES


def add_file(shard, name, data):
    info = tarfile.TarInfo(name)
    info.size = len(data)
    shard.addfile(info, io.BytesIO(data))


def write_shards(directory, samples):
    paths = []
    for first in range(0, len(samples), SHARD_SAMPLES):
        paths.append(f'{directory}/train-{len(paths):06d}.tar')
        with tarfile.open(paths[-1], 'w') as shard:
            for key, image, metadata, label in samples[first:first + SHARD_SAMPLES]:
                add_file(shard, f'{key}.cls', str(label).encode())
                add_file(shard, f'{key}.json', json.dumps(metadata).encode())
                add_file(shard, f'{key}.rgb', image)
    return paths


def read_samples(path):
    key, files = None, {}
    with tarfile.open(path, 'r|') as shard:
        for entry in shard:
            stem, kind = entry.name.split('.')
            if stem != key:
                if files:
                    yield files
                key, files = stem, {}
            files[kind] = shard.extractfile(entry).read()
    if files:
        yield files


def main():
    directory, count = sys.argv[1], int(sys.argv[2])
    rng = numbers(303)
    samples = [make_sample(number, rng) for number in range(count)]
    started = time.perf_counter()
    paths = write_shards(directory, samples)
    read = files_read = image_bytes = checksum = 0
    label_counts = [0] * CLASSES
    for path in paths:
        for files in read_samples(path):
            label = int(files['cls'])
            metadata = json.loads(files['json'])
            image = files['rgb']
            assert len(image) == metadata['height'] * metadata['width'] * 3
            total = sum(image) + len(metadata['caption']) * 7 + metadata['width']
            checksum = (checksum * 31 + total + label) % 1000000007
            label_counts[label] += 1
            read += 1
            files_read += len(files)
            image_bytes += len(image)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'tar_shards samples={read} shards={len(paths)} files={files_read} '
          f'bytes={image_bytes} top_class={max(label_counts)} checksum={checksum}')


main()
