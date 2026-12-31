"""torch.stft and the mel steps of Whisper's audio.py on the same clips."""
import math
import sys
import time

import torch

RATE = 16000
RECORDING = 960000
WINDOW = 400
SIZE = 512
HOP = 160
MELS = 80


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_recording(rng):
    samples = []
    low = high = 0.0
    for i in range(RECORDING):
        t = i / RATE
        low += 150.0 + 90.0 * math.sin(t * 1.7)
        high += 1900.0 + 1300.0 * math.sin(t * 0.6)
        loudness = 0.5 + 0.5 * math.sin(t * 5.0)
        tone = (9000.0 * math.sin(math.tau * low / RATE)
                + 3000.0 * math.sin(math.tau * high / RATE))
        samples.append(int(tone * loudness + (next(rng) % 401 - 200)))
    return torch.tensor(samples, dtype=torch.int16)


def mel_filters():
    top = 2595.0 * math.log10(1.0 + RATE / 2 / 700.0)
    mels = torch.arange(MELS + 2, dtype=torch.float64) * top / (MELS + 1)
    edges = 700.0 * (10.0 ** (mels / 2595.0) - 1.0)
    at = torch.arange(SIZE // 2 + 1, dtype=torch.float64) * RATE / SIZE
    left, middle, right = edges[:-2, None], edges[1:-1, None], edges[2:, None]
    rising = (at - left) / (middle - left)
    falling = (right - at) / (right - middle)
    weights = torch.minimum(rising, falling).clamp(min=0) * 2.0 / (right - left)
    return weights.float()


def log_mel(clip, window, filters):
    audio = clip.float() / 32768.0
    stft = torch.stft(audio, SIZE, HOP, win_length=WINDOW, window=window, return_complex=True)
    power = stft[..., :-1].abs() ** 2
    log_spec = (filters @ power).clamp(min=1e-10).log10()
    log_spec = torch.maximum(log_spec, log_spec.max() - 8.0)
    return ((log_spec + 4.0) / 4.0).T


def main():
    torch.set_num_threads(1)
    clips, length = int(sys.argv[1]), int(sys.argv[2]) * RATE
    rng = numbers(309)
    recording = make_recording(rng)
    window = torch.hann_window(WINDOW)
    filters = mel_filters()
    places = torch.arange(MELS, dtype=torch.float64)
    frames = 0
    total = squares = slope = 0.0
    started = time.perf_counter()
    for _ in range(clips):
        first = next(rng) % (RECORDING - length)
        rows = log_mel(recording[first:first + length], window, filters).double()
        turns = torch.arange(frames, frames + len(rows)) % 3
        total += rows.sum().item()
        squares += (rows * rows).sum().item()
        slope += ((rows @ places) * turns).sum().item()
        frames += len(rows)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    values = frames * MELS
    print(f'mel_spectrogram clips={clips} frames={frames} mean={total / values:.4f} '
          f'square={squares / values:.4f} slope={slope / values:.3f}')


main()
