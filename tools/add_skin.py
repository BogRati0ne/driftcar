#!/usr/bin/env python3
"""Готовит скин-дополнение: вырезает фон, поворачивает носом вправо, пишет addons/ключ.png и строку в addons/index.txt.
Нужны pillow, numpy, opencv-python."""
import argparse, hashlib, pathlib, re
import cv2, numpy as np
from PIL import Image

p = argparse.ArgumentParser()
p.add_argument('image'); p.add_argument('key'); p.add_argument('name', help='например "Nissan/красный"')
p.add_argument('--size', type=float, default=1.0)
p.add_argument('--nose', choices=['down', 'up', 'left', 'right'], default='down')
p.add_argument('--hole', action='append', default=[], metavar='X0,Y0,X1,Y1', help='сквозной просвет, например под антикрылом')
p.add_argument('--edge', type=float, default=13, help='яркость, ниже которой это уже чёрный контур машины: 13, если тень вокруг густая, 27, если контур светлее')
p.add_argument('--gap', type=int, default=3, help='щели в контуре уже этого числа точек считаются закрытыми')
p.add_argument('--grey', action='store_true', help='машина или антикрыло серые: фоном считается только явно зелёное и песочное')
p.add_argument('--wheels', help='колёса в половинах длины машины: перед x,y, зад x,y, половина длины, половина ширины[,линия среза нарисованных колёс], например 0.50,0.385,-0.60,0.385,0.175,0.066')
p.add_argument('--lights', action='store_true', help='на машине гирлянда: её лампочки будут светиться')
p.add_argument('--preview', help='куда положить картинку для проверки')
o = p.parse_args()
assert re.fullmatch(r'[a-z0-9_]{1,40}', o.key), 'ключ: латинские буквы, цифры и _'
assert '|' not in o.name and 0.5 <= o.size <= 1.5

if o.wheels:
    n = [float(v) for v in o.wheels.split(',')]
    assert len(n) in (6, 7) and all(abs(v) <= 1 for v in n), 'в --wheels нужно 6 или 7 чисел от -1 до 1'

im = Image.open(o.image)
a = np.array(im.convert('RGBA')).astype(np.float32)
if a[..., 3].min() > 250:  # фон непрозрачный: зеленоватый вокруг чёрного контура машины
    r, g, b = a[..., 0], a[..., 1], a[..., 2]
    ground = ((g >= b - 2) & (r < g + 14) & (a[..., :3].max(2) > o.edge)).astype(np.uint8)
    if o.grey:
        m = [cv2.GaussianBlur(q, (0, 0), 1.5) for q in (r, g, b)]  # без крапинок
        ground &= ((m[1] - m[0] > np.maximum(2, m[1] * 0.07)) | (m[1] - m[2] > np.maximum(4, m[1] * 0.10))).astype(np.uint8)
    ground = cv2.morphologyEx(ground, cv2.MORPH_OPEN, np.ones((3, 3), np.uint8))
    wide = cv2.morphologyEx(ground, cv2.MORPH_OPEN, np.ones((o.gap, o.gap), np.uint8))  # в щели контура фон не затекает
    _, l = cv2.connectedComponents(wide, connectivity=4)
    out = (l == l[5, 5]).astype(np.uint8)
    for _ in range(o.gap // 2 + 1):  # вернуть углы, срезанные вместе со щелями
        out = cv2.dilate(out, np.ones((3, 3), np.uint8)) & ground
    car = cv2.morphologyEx(1 - out, cv2.MORPH_OPEN, np.ones((7, 7), np.uint8))
    _, l, st, _ = cv2.connectedComponentsWithStats(car, connectivity=4)
    car = (l == 1 + st[1:, 4].argmax()).astype(np.uint8)
    _, l = cv2.connectedComponents(1 - car, connectivity=4)
    car = (l != l[5, 5]).astype(np.uint8)
    for h in o.hole:
        x0, y0, x1, y1 = map(int, h.split(','))
        m = np.zeros_like(car); m[y0:y1, x0:x1] = 1
        m &= ((g >= b) & (r < g + 6) & (a[..., :3].max(2) > 8)).astype(np.uint8)
        car[cv2.morphologyEx(m, cv2.MORPH_OPEN, np.ones((3, 3), np.uint8)) > 0] = 0
    a[..., 3] = car * 255.0
ys, xs = np.where(a[..., 3] > 8)
a = np.pad(a[ys.min():ys.max() + 1, xs.min():xs.max() + 1], ((2, 2), (2, 2), (0, 0)))
rgb = cv2.bilateralFilter(np.ascontiguousarray(a[..., :3]), 9, 28, 3)
a = np.dstack([rgb * a[..., 3:] / 255, a[..., 3:]])
a = np.ascontiguousarray(np.rot90(a, {'down': 1, 'left': 2, 'up': 3, 'right': 0}[o.nose]))
assert a.shape[1] > a.shape[0], 'машина должна получиться длинной: проверь --nose'
a = cv2.resize(a, (400, round(400 * a.shape[0] / a.shape[1])), interpolation=cv2.INTER_AREA)
al = a[..., 3:]
rgb = np.round(np.where(al > 0, a[..., :3] * 255 / np.maximum(al, 1), 0) / 4) * 4
out = Image.fromarray(np.dstack([rgb, al]).clip(0, 255).round().astype(np.uint8), 'RGBA')

d = pathlib.Path(__file__).resolve().parent.parent / 'addons'
f = d / f'{o.key}.png'
out.save(f, optimize=True)
line = f'{o.key}|{o.name}|{o.size}|{hashlib.sha256(f.read_bytes()).hexdigest()}'
idx = d / 'index.txt'
rows = idx.read_text('utf-8').splitlines()
old = next((l.split('|') for l in rows if l.split('|')[0] == o.key), [])
w = o.wheels or (old[4] if len(old) > 4 else '')  # при замене картинки колёса остаются прежними
lit = '|огни' if o.lights or len(old) > 5 and old[5] == 'огни' else ''
if w or lit: line += f'|{w}{lit}'
if not w: print('колёса не заданы: у этой машины они не будут поворачивать, см. --wheels')
rows = [l for l in rows if l.split('|')[0] != o.key]
idx.write_text('\n'.join(rows + [line]) + '\n', 'utf-8')
if o.preview:
    s = Image.new('RGBA', (out.width * 2 + 40, out.height * 2 + 40), (120, 150, 110, 255))
    q = out.resize((out.width * 2, out.height * 2), 0); s.paste(q, (20, 20), q); s.convert('RGB').save(o.preview)
print(line, f.stat().st_size, 'байт', out.size)
