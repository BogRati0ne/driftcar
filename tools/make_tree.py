#!/usr/bin/env python3
"""Ёлка для маршрута Christmas: вырезать фон. make_tree.py картинка.png   Нужны pillow, numpy, opencv-python.
Огоньки на ней программа находит сама, см. src/tree.rs"""
import pathlib, sys
import cv2, numpy as np
from PIL import Image
out = pathlib.Path(__file__).resolve().parent.parent / 'assets' / 'stage' / 'tree.png'
a = np.array(Image.open(sys.argv[1]).convert('RGB')).astype(np.float32)
s = cv2.GaussianBlur(a, (0, 0), 1.5); v = s.max(2); sat = v - s.min(2)
# фон тусклый, ёлка обведена чёрным: заливаем от угла до контура, в щели между ветками не затекаем
ground = ((v > 20) & (sat < 34) & (v < 110)).astype(np.uint8)
ground = cv2.morphologyEx(ground, cv2.MORPH_OPEN, np.ones((9, 9), np.uint8))
_, l = cv2.connectedComponents(ground, connectivity=4)
m = (l != l[9, 9]).astype(np.uint8)
m = cv2.erode(m, np.ones((3, 3), np.uint8))
# вокруг звезды нарисовано сияние: его программа делает сама, поэтому здесь только звезда с каймой
top = 405
star = cv2.dilate(((v > 165) & (sat > 90)).astype(np.uint8), np.ones((13, 13), np.uint8))
m[:top] &= star[:top]
_, l, st, _ = cv2.connectedComponentsWithStats(m, connectivity=8)
m = (l == 1 + st[1:, 4].argmax()).astype(np.uint8)
ys, xs = np.where(m)
c = np.dstack([a * m[..., None], m * 255.0])[ys.min() - 2:ys.max() + 3, xs.min() - 2:xs.max() + 3]
h = 460; w = round(c.shape[1] * h / c.shape[0])
c = cv2.resize(c, (w, h), interpolation=cv2.INTER_AREA)
al = c[..., 3:]; rgb = np.round(np.where(al > 0, c[..., :3] * 255 / np.maximum(al, 1), 0) / 4) * 4
Image.fromarray(np.dstack([rgb, al]).clip(0, 255).round().astype(np.uint8), 'RGBA').save(out, optimize=True)
print(w, h, out.stat().st_size)
