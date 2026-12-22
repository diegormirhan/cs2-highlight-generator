"""The sounds of a saved clip, and the whoosh of the videos -> src-tauri/sounds/*.wav, made from scratch (nobody's
copyright). Each of the clips' imitates an instrument, in stereo and in the same small room.   python assets/make_sounds.py (needs numpy)"""
import wave
from pathlib import Path

import numpy as np

RATE = 48000
OUT = Path(__file__).resolve().parent.parent / "src-tauri" / "sounds"
rng = np.random.default_rng(7)
D4, A4, D5, FS5, A5 = 293.66, 440.0, 587.33, 739.99, 880.0


def time(seconds):
    return np.arange(int(seconds * RATE)) / RATE


def dark(x, hz):
    """Takes away what is above `hz`, gently."""
    f = np.fft.rfftfreq(len(x), 1 / RATE)
    return np.fft.irfft(np.fft.rfft(x) / np.sqrt(1 + (f / hz) ** 4), len(x))


def struck(hz, modes, knock=0.0, seconds=1.3):
    """A bar hit by a soft mallet. modes: (times the pitch, level, seconds to fade). High ones die first, as in real ones."""
    t = time(seconds)
    body = sum(a * np.exp(-t / fade) * np.sin(2 * np.pi * hz * k * t) for k, a, fade in modes)
    mallet = dark(rng.standard_normal(len(t)) * np.exp(-t / 0.006), 900)
    return (body + knock * mallet / np.abs(mallet).max()) * np.minimum(1, t / 0.003)


def piano(hz, seconds=1.5):
    """A piano with felt over the strings: two strings a hair apart, and high partials that are soft and short."""
    t = time(seconds)
    x = np.zeros(len(t))
    for k in range(1, 9):
        pitch = hz * k * np.sqrt(1 + 0.0004 * k * k)  # stiff strings: partials a little sharp
        fade = 0.55 / k**0.8
        fall = 0.65 * np.exp(-t / (fade * 0.35)) + 0.35 * np.exp(-t / fade)  # quick at first, then it sings
        x += np.exp(-0.75 * (k - 1)) * fall * (np.sin(2 * np.pi * pitch * t) + np.sin(2 * np.pi * pitch * 1.0006 * t + 0.4))
    felt = dark(rng.standard_normal(len(t)) * np.exp(-t / 0.009), 500)
    return (x + 0.18 * felt / np.abs(felt).max()) * np.minimum(1, t / 0.004)


def whoosh(seconds=0.75, peak=0.35):
    """Air rushing past: noise whose pitch climbs to the peak and falls after it."""
    t = time(seconds)
    f = np.fft.rfftfreq(len(t), 1 / RATE)
    air = np.fft.rfft(np.random.default_rng(8).standard_normal(len(t)))
    near = np.exp(-(((t - peak) / np.where(t < peak, 0.14, 0.12)) ** 2))
    out = np.zeros(len(t))
    for hz in np.geomspace(150, 3500, 24):
        band = np.fft.irfft(air * np.exp(-((np.log(np.maximum(f, 1) / hz) / 0.18) ** 2)), len(t))
        center = np.log(200) + (np.log(2200) - np.log(200)) * near
        out += band / band.std() * np.exp(-(((np.log(hz) - center) / 0.5) ** 2))
    return out * near


WOOD = ((1, 1.0, 0.3), (3.93, 0.22, 0.07), (9.2, 0.06, 0.025))
TINE = ((1, 1.0, 0.36), (2.0, 0.1, 0.12), (5.6, 0.13, 0.05), (9.1, 0.04, 0.02))
GLASS = ((1, 1.0, 0.42), (1.003, 0.5, 0.42), (2.0, 0.22, 0.2), (2.76, 0.12, 0.12), (5.4, 0.035, 0.06))
# (start, left -1 .. 1 right, level, sound)
SOUNDS = {
    "marimba": [(0, -0.25, 1, struck(A4, WOOD, 0.25)), (0.11, 0.25, 1, struck(D5, WOOD, 0.22))],
    "kalimba": [(i * 0.085, pan, level, struck(hz, TINE, 0.12)) for i, (hz, pan, level) in enumerate(((D5, -0.3, 0.8), (FS5, 0, 0.8), (A5, 0.3, 1)))],
    "cristal": [(0, -0.3, 0.8, struck(D5, GLASS)), (0.075, 0.3, 0.8, struck(A5, GLASS)), (0.075, 0, 0.35, struck(D4, GLASS))],
    "piano": [(0, -0.2, 0.8, piano(D4)), (0, 0.1, 0.7, piano(A4)), (0.13, 0.2, 1, piano(FS5))],
    "whoosh": [(0, 0, 1, whoosh())],
}


def room(x, wet):
    """Mixes in the echo of a small room, different in each ear."""
    t = time(0.9)
    out = []
    for ear in x:
        tail = dark(rng.standard_normal(len(t)), 3200) * np.exp(-t / 0.16) * np.minimum(1, t / 0.012)
        n = len(ear) + len(t)
        echo = np.fft.irfft(np.fft.rfft(ear, n) * np.fft.rfft(tail / np.sqrt((tail**2).sum()), n), n)[: len(ear)]
        out.append(ear + wet * echo)
    return np.array(out)


def mix(parts):
    out = np.zeros((2, int(1.7 * RATE)))
    for start, pan, level, x in parts:
        i, x = int(start * RATE), level * x / np.abs(x).max()
        x *= np.minimum(1, (len(x) - np.arange(len(x))) / (0.4 * RATE))  # no click where the note ends
        for ear, gain in enumerate((np.cos((pan + 1) * np.pi / 4), np.sin((pan + 1) * np.pi / 4))):
            out[ear, i : i + len(x)] += gain * x[: out.shape[1] - i]
    out = room(out, 0.3)
    # the same loudness for all: the strongest 0.2 s
    power = np.convolve((out**2).mean(0), np.ones(RATE // 5) / (RATE // 5), "valid").max()
    out *= 0.15 / np.sqrt(power)
    out = 0.8 * np.tanh(out / 0.8)
    return out * np.minimum(1, (out.shape[1] - np.arange(out.shape[1])) / (0.25 * RATE))


if __name__ == "__main__":
    for name, parts in SOUNDS.items():
        with wave.open(str(OUT / f"{name}.wav"), "wb") as w:
            w.setparams((2, 2, RATE, 0, "NONE", ""))
            w.writeframes((mix(parts).T * 32767).astype("<i2").tobytes())
