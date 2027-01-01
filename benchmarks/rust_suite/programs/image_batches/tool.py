"""PyTorch making the same batches: crop, bilinear resize, mirror and normalise."""
import sys
import time

import torch
import torch.nn.functional as F

PHOTOS = 48
SIDE = 64
BATCH = 32
SMALLEST_CROP = 24
MEANS = torch.tensor([0.485, 0.456, 0.406]).view(3, 1, 1)
DEVIATIONS = torch.tensor([0.229, 0.224, 0.225]).view(3, 1, 1)


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_photo(rng):
    height = 40 + next(rng) % 90
    width = 40 + next(rng) % 90
    down = next(rng) % 5
    right = next(rng) % 5
    noise = torch.tensor([next(rng) for _ in range(height * width)]).view(height, width)
    rows = torch.arange(height).view(-1, 1) * down
    columns = torch.arange(width).view(1, -1) * right
    channels = [rows + columns + channel * 40 + (noise >> channel * 8 & 63)
                for channel in range(3)]
    return (torch.stack(channels) % 256).to(torch.uint8)


def make_sample(photo, rng):
    _, full_height, full_width = photo.shape
    height = SMALLEST_CROP + next(rng) % (full_height - SMALLEST_CROP + 1)
    width = SMALLEST_CROP + next(rng) % (full_width - SMALLEST_CROP + 1)
    top = next(rng) % (full_height - height + 1)
    left = next(rng) % (full_width - width + 1)
    mirrored = next(rng) % 2 == 1
    crop = photo[:, top:top + height, left:left + width].float().div(255)
    image = F.interpolate(crop[None], size=(SIDE, SIDE), mode='bilinear',
                          align_corners=False)[0]
    if mirrored:
        image = image.flip(-1)
    return image.sub(MEANS).div(DEVIATIONS), mirrored


def main():
    torch.set_num_threads(1)
    count = int(sys.argv[1])
    rng = numbers(307)
    photos = [make_photo(rng) for _ in range(PHOTOS)]
    weights = (torch.arange(SIDE).view(1, 1, -1)
               + torch.arange(SIDE).view(1, -1, 1) * torch.arange(3).view(-1, 1, 1)).double()
    values = mirrored = 0
    total = squares = slope = 0.0
    started = time.perf_counter()
    for first in range(0, count, BATCH):
        images = []
        for _ in range(min(BATCH, count - first)):
            image, flipped = make_sample(photos[next(rng) % PHOTOS], rng)
            images.append(image)
            mirrored += flipped
        batch = torch.stack(images).double()
        values += batch.numel()
        total += batch.sum().item()
        squares += (batch * batch).sum().item()
        slope += (batch * weights).sum().item()
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    print(f'image_batches samples={count} mirrored={mirrored} mean={total / values:.5f} '
          f'square={squares / values:.5f} slope={slope / values:.3f}')


main()
