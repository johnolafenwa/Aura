#!/usr/bin/env python3
"""Checks the values in the .out files with PyTorch.

    python3 check_values.py

Every function of gradients.tc and the three models are written again here by
hand. The values and gradients that the .out files show must be within 0.0002 of
PyTorch's, and so must the losses of training.
"""
import pathlib
import re

import torch
import torch.nn.functional as F

HERE = pathlib.Path(__file__).resolve().parent
torch.set_default_dtype(torch.float64)


def attention(x, wq, wk, wv, wo):
    batch, seq, model = x.shape
    q, k, v = ((x @ w).view(batch, seq, 2, model // 2).transpose(1, 2) for w in (wq, wk, wv))
    scores = q @ k.transpose(-1, -2) / (model // 2) ** 0.5
    scores = scores - 1000 * torch.ones(seq, seq).triu(1)
    return (scores.softmax(-1) @ v).transpose(1, 2).reshape(batch, seq, model) @ wo


def norm(x, gain):
    x = x - x.mean(-1, keepdim=True)
    return x / (x.square().mean(-1, keepdim=True) + 0.00001).sqrt() * (1 + gain)


def transformer(tokens, targets, embed, place, wq, wk, wv, wo, g1, g2, up, down, out):
    h = embed[tokens.long()] + place
    h = h + attention(norm(h, g1), wq, wk, wv, wo)
    h = h + F.silu(norm(h, g2) @ up) @ down
    return F.cross_entropy((h @ out).flatten(0, 1), targets.long().flatten())


def mlp(x, labels, first, w, b, last):
    h = torch.tanh(x @ first)
    for i in range(2):
        h = h + torch.relu(h @ (w[i] / 4) + b[i])
    return F.cross_entropy(h @ last, labels.long())


def convnet(images, labels, k1, b1, k2, b2, w):
    a = F.max_pool2d(torch.relu(F.conv2d(images, k1, b1, padding=1)), 2)
    c = torch.relu(F.conv2d(a, k2, b2, stride=2, padding=1))
    return F.cross_entropy(c.flatten(1) @ w, labels.long())


SMALL = {
    'neg': lambda x: (-x).sum(),
    'curves': lambda x: (x.exp() * x.log()).sum(),
    'roots': lambda x: x.sqrt().sum(),
    'tanhs': lambda x: x.tanh().sum(),
    'bends': lambda x: (x.relu() + 2 * x.abs()).sum(),
    'four': lambda x, y: ((x + y) * (x - y) / y).sum(),
    'most': lambda x, y: (torch.maximum(x, y) * torch.minimum(x, y) * 2 + y.clamp(min=1)).sum(),
    'sums': lambda x, y: (x.sum(1) * y).sum(),
    'tops': lambda x, y: (x.amax(0) * y).sum() + x.amax(),
    'moves': lambda x, y: (x[:, 1].T * x.sum(1).reshape(4, 2) * y).sum(),
    'products': lambda x, w: (x @ w).square().sum(),
    'batches': lambda x, w, v: (x @ w @ v).tanh().sum(),
    'tables': lambda t, x: t[x.long()].square().sum(),
    'softs': lambda x, y: (x.softmax(1) * y).sum() + (x.log_softmax(0) * y).sum(),
    'pictures': lambda x, k: F.conv2d(x, k, stride=2, padding=1).square().sum(),
    'swish': lambda x: F.silu(x).mean(),
    'layered': lambda x, w: (x * w[0] * w[1] * w[0]).sum(),
    'unused': lambda x, y, z: (x * (z > 0)).sum() + 0 * y.sum() + 0 * z.sum(),
    'itself': lambda x: x * 1,
    'nothing': lambda x: 2 + 0 * x.sum(),
}


def filled(shape, seed, low, high):
    values = []
    for _ in range(torch.Size(shape).numel()):
        seed = seed * 48271 % 2147483647
        values.append(low + (high - low) * (seed % 257) / 256)
    return torch.tensor(values).reshape(shape)


def near(what, found, wanted):
    difference = (torch.as_tensor(found) - torch.as_tensor(wanted)).abs().max().item()
    assert difference < 0.0002, f'{what} is off by {difference}'
    return torch.as_tensor(found).numel()


def check(name, functions):
    """Follows a script's output, and computes what each `run` should show."""
    lines = (HERE / name).read_text().split('\n')
    count, models, shapes, inputs = 0, iter([mlp, transformer, convnet]), {}, {}
    i = 0
    while i < len(lines):
        words = lines[i].split()
        i += 1
        if words[:2] == ['>', 'program'] and functions is None:
            function = next(models)
        elif words[:2] == ['>', 'lower']:
            function, shapes, inputs = functions.get(words[2]) if functions else function, {}, {}
        elif words[1:3] == ['=', 'input']:
            sizes = re.findall('[0-9]+', lines[i - 1].split(' : ')[1])
            shapes[words[3]] = [int(n) for n in sizes]
        elif words[:2] == ['>', 'fill']:
            inputs[words[2]] = (int(words[3]), float(words[4]), float(words[5]))
        elif words[:2] == ['>', 'set']:
            inputs[words[2]] = [float(w) for w in words[3:]]
        elif words[:2] == ['>', 'run'] or words[:2] == ['>', 'train']:
            if not shapes:  # The graph is printed after this run.
                for line in lines[i:]:
                    if found := re.fullmatch(r'%\d+ = input (\w+) : \[(.*)\]', line):
                        shapes[found[1]] = [int(n) for n in re.findall('[0-9]+', found[2])]
                    elif shapes and not found:
                        break
            values = []
            for key, shape in shapes.items():
                given = inputs.get(key, (1, 0.0, 0.0))
                made = filled(shape, *given) if isinstance(given, tuple) else torch.tensor(given).reshape(shape)
                values.append(made.requires_grad_())
            if words[1] == 'run':
                loss = function(*values)
                grads = dict(zip(shapes, torch.autograd.grad(loss, values, allow_unused=True)))
                while i < len(lines) and lines[i] and not lines[i].startswith('>'):
                    label = lines[i].split(' [')[0]
                    i += 1
                    numbers = []
                    while lines[i].startswith('  '):
                        numbers += [float(w) for w in lines[i].split()]
                        i += 1
                    wanted = loss if label == 'value' else grads[label[5:]]
                    count += near(f'{name} {i} {label}', numbers, wanted.detach().flatten())
            else:
                trained = [v for k, v in zip(shapes, values) if k not in ('x', 'labels', 'images', 'tokens', 'targets')]
                steps = {}
                for step in range(1, int(words[2]) + 1):
                    loss = function(*values)
                    steps[step] = loss.item()
                    with torch.no_grad():
                        for v, g in zip(trained, torch.autograd.grad(loss, trained)):
                            v -= float(words[3]) * g
                while found := re.fullmatch('step ([0-9]+) loss=(.*)', lines[i]):
                    count += near(f'{name} {i}', float(found[2]), steps[int(found[1])])
                    i += 1
    print(f'{name}: {count} numbers agree with PyTorch')


check('gradients.out', SMALL)
check('models.out', None)
