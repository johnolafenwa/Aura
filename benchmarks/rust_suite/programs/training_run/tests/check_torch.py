#!/usr/bin/env python3
"""Compare the model and the training steps with PyTorch.

    python3 check_torch.py <binary>...

The binary writes first values, gradients and checkpoints. PyTorch works out the same
loss, gradients and updates in float32 from the first values. It needs torch and numpy.
"""
import json
import math
import pathlib
import subprocess
import sys
import tempfile

import numpy as np
import torch
from torch.nn import functional

torch.set_num_threads(1)
SHAPES = {
    'gelu tied': ('gelu', True, 2, 4, 16, 8, 0),
    'relu apart': ('relu', False, 1, 2, 24, 12, 7),
    'silu tied': ('silu', True, 3, 1, 8, 20, 0),
    'gelu apart': ('gelu', False, 4, 8, 32, 5, 50),
}
SETTINGS = '''[model]
width = {width}
heads = {heads}
layers = {layers}
context = {context}
hidden = {hidden}
activation = "{activation}"
tied = {tied}
scale = 0.2
[data]
path = "data"
batch = 6
[optimizer]
rate = 0.01
clip = 0.7
[schedule]
steps = 6
warmup = 2
'''


def read_tensors(path):
    data = path.read_bytes()
    size = int.from_bytes(data[:8], 'little')
    header = json.loads(data[8:8 + size])
    tensors = {}
    for name, entry in header.items():
        if name != '__metadata__':
            start, end = entry['data_offsets']
            values = np.frombuffer(data[8 + size + start:8 + size + end], '<f4').copy()
            tensors[name] = torch.from_numpy(values).reshape(entry['shape'])
    return tensors


class Model:
    def __init__(self, weights, shape):
        self.activation, self.tied, self.layers, self.heads, self.width, *_ = shape
        self.weights = {name: value.requires_grad_() for name, value in weights.items()}

    def linear(self, x, name):
        return functional.linear(x, self.weights[name + '.weight'].T, self.weights[name + '.bias'])

    def norm(self, x, name):
        return functional.layer_norm(x, [self.width], self.weights[name + '.weight'], self.weights[name + '.bias'])

    def loss(self, inputs, targets):
        windows, places = inputs.shape
        x = self.weights['embed.tokens.weight'][inputs] + self.weights['embed.positions.weight'][:places]
        for i in range(self.layers):
            block = f'blocks.{i}.'
            mixed = self.linear(self.norm(x, block + 'norm1'), block + 'attention.input')
            q, k, v = (part.view(windows, places, self.heads, -1).transpose(1, 2)
                       for part in mixed.split(self.width, 2))
            heads = functional.scaled_dot_product_attention(q, k, v, is_causal=True)
            x = x + self.linear(heads.transpose(1, 2).reshape(windows, places, -1), block + 'attention.output')
            wide = self.linear(self.norm(x, block + 'norm2'), block + 'feed.input')
            wide = {'gelu': lambda y: functional.gelu(y, approximate='tanh'), 'relu': functional.relu,
                    'silu': functional.silu}[self.activation](wide)
            x = x + self.linear(wide, block + 'feed.output')
        head = self.weights['embed.tokens.weight' if self.tied else 'head.weight']
        scores = self.norm(x, 'norm') @ head.T
        return functional.cross_entropy(scores.flatten(0, 1), targets.flatten())


class Work:
    """A directory in which the binary runs scripts."""

    def __init__(self, binary, path):
        self.binary, self.path = binary, pathlib.Path(path)

    def run(self, *lines):
        script = self.path / 'x.script'
        script.write_text('\n'.join(lines) + '\n')
        result = subprocess.run([self.binary, 'script', script, self.path], capture_output=True, timeout=60)
        text = result.stdout.decode()
        assert result.returncode == 0 and 'error' not in text, text
        return text.splitlines()

    def batches(self, count, context):
        """The windows of the first batches, cut from the shards."""
        shards = []
        for file in sorted((self.path / 'data').glob('train-*.tok')):
            data = file.read_bytes()
            documents = int.from_bytes(data[12:16], 'little')
            shards.append(np.frombuffer(data[32 + 4 * documents:], '<u2').astype(np.int64))
        for line in self.run(f'batches a.toml count={count} epoch=0 position=0'):
            windows = []
            for word in line.split(' ')[1:]:
                shard, window = map(int, word.split(':'))
                windows.append(shards[shard][window * context:][:context + 1])
            rows = torch.from_numpy(np.stack(windows))
            yield rows[:, :-1], rows[:, 1:]


def difference(ours, theirs):
    """The largest difference, against the largest number of the tensor."""
    return float((ours - theirs).abs().max() / theirs.abs().max().clamp(min=1e-6))


def check(binary, shape):
    activation, tied, layers, heads, width, context, hidden = shape
    with tempfile.TemporaryDirectory() as path:
        work = Work(binary, path)
        (work.path / 'a.toml').write_text(SETTINGS.format(
            width=width, heads=heads, layers=layers, context=context, hidden=hidden or 4 * width,
            activation=activation, tied=str(tied).lower()))
        work.run('corpus c.jsonl documents=50 seed=1', 'prepare c.jsonl data shard_tokens=900 validation=0')
        printed = work.run('weights a.toml w', 'gradients a.toml g')[1]
        model = Model(read_tensors(work.path / 'w'), shape)
        ours = read_tensors(work.path / 'g')
        batches = list(work.batches(6, context))
        loss = model.loss(*batches[0])
        loss.backward()
        assert printed.startswith(f'loss={loss.item():.3f} '), (printed, loss.item())
        assert list(ours) == list(model.weights)
        gradient = max(difference(ours[name], value.grad) for name, value in model.weights.items())

        plain = [value for name, value in model.weights.items()
                 if any(part in name for part in ('bias', 'norm', 'positions'))]
        decayed = [value for value in model.weights.values() if all(value is not other for other in plain)]
        optimizer = torch.optim.AdamW([{'params': decayed, 'weight_decay': 0.01},
                                       {'params': plain, 'weight_decay': 0.0}], lr=0.01)
        clipped = 0
        for step, batch in enumerate(batches, 1):
            optimizer.zero_grad()
            model.loss(*batch).backward()
            clipped += float(torch.nn.utils.clip_grad_norm_(model.weights.values(), 0.7)) > 0.7
            rate = 0.01 * step / 2 if step <= 2 else 0.001 + 0.009 * (1 + math.cos(math.pi * (step - 2) / 4)) / 2
            for group in optimizer.param_groups:
                group['lr'] = rate
            optimizer.step()
        state = work.run('open a.toml r', 'run', 'state')[-1]
        assert f' clipped={clipped} ' in state, (state, clipped)
        trained = read_tensors(work.path / 'r/checkpoints/step-00000006/model.safetensors')
        for name in trained:
            # The keys' bias has no effect, so its gradient is only rounding noise.
            if name.endswith('attention.input.bias'):
                trained[name][width:2 * width] = model.weights[name].detach()[width:2 * width]
        weight = max(difference(trained[name], value.detach()) for name, value in model.weights.items())
    assert gradient < 1e-4 and weight < 1e-3, (gradient, weight)
    return f'loss={loss.item():.3f} gradients within {gradient:.1e}, weights after 6 steps ({clipped} clipped) within {weight:.1e}'


def main():
    failed = 0
    for binary in sys.argv[1:]:
        binary = str(pathlib.Path(binary).resolve())
        for name, shape in SHAPES.items():
            try:
                print(f'pass {name}: {check(binary, shape)}')
            except AssertionError as error:
                failed += 1
                print(f'FAIL {name}: {error}')
    sys.exit(1 if failed else 0)


main()
