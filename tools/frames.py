"""Build agent/frames.txt (atlas frame names) from the game's CRI CPK packs.

usage: python3 -I tools/frames.py <pack.cpk>... > agent/frames.txt
Pass packs in the game's bind order (built-in packs first, then downloaded Ver* packs as
logged by `CriUtilFileLoader::lastingBindCpk`): later packs override earlier ones.
Output: '#<texture path>' then '<x> <y> <w> <h> <name>' per frame (texture pixels)."""
import plistlib, re, struct, sys


def unmask(b):
    m, out = 0x655f, bytearray(b)
    for i in range(len(out)): out[i] ^= m & 0xFF; m = (m * 0x4115) & 0xFFFFFFFF
    return bytes(out)

def utf(b, o):
    if b[o:o+4] != b'@UTF':
        n = struct.unpack('>I', unmask(b[o:o+8])[4:])[0]
        b, o = unmask(b[o:o+8+n]), 0
    assert b[o:o+4] == b'@UTF', b[o:o+4]
    base = o + 8
    _, rows, strs, data, _, nf, rsz, nr = struct.unpack('>HHIIIHHI', b[o+8:o+32])
    s = lambda off: b[base+strs+off:b.index(b'\0', base+strs+off)].decode('utf8', 'replace')
    fmt = {0:'>B',1:'>b',2:'>H',3:'>h',4:'>I',5:'>i',6:'>Q',7:'>q',8:'>f'}
    def val(t, p):
        if t in fmt: n = struct.calcsize(fmt[t]); return struct.unpack(fmt[t], b[p:p+n])[0], n
        if t == 0xA: return s(struct.unpack('>I', b[p:p+4])[0]), 4
        if t == 0xB: a, n = struct.unpack('>II', b[p:p+8]); return b[base+data+a:base+data+a+n], 8
        raise ValueError(t)
    cols, p = [], o + 32
    for _ in range(nf):
        fl, nm = b[p], struct.unpack('>I', b[p+1:p+5])[0]; p += 5
        c = [s(nm), fl & 0xF0, fl & 0x0F, None]
        if c[1] == 0x30: c[3], n = val(c[2], p); p += n
        cols.append(c)
    out = []
    for r in range(nr):
        q, row = base + rows + r * rsz, {}
        for nm, st, t, cv in cols:
            if st == 0x50: row[nm], n = val(t, q); q += n
            elif st == 0x30: row[nm] = cv
        out.append(row)
    return out

def layla(d):
    usz, hoff = struct.unpack('<II', d[8:16])
    res = bytearray(usz + 0x100)
    res[:0x100] = d[hoff+0x10:hoff+0x110]
    ip, pool, left, outn, end = len(d) - 0x100 - 1, 0, 0, 0, 0x100 + usz - 1
    def bits(n):
        nonlocal ip, pool, left
        v = 0
        while n:
            if not left: pool, left, ip = d[ip], 8, ip - 1
            k = min(left, n); v = (v << k) | ((pool >> (left - k)) & ((1 << k) - 1)); left -= k; n -= k
        return v
    while outn < usz:
        if bits(1):
            off, ln = end - outn + bits(13) + 3, 3
            for w in (2, 3, 5, 8):
                x = bits(w); ln += x
                if x != (1 << w) - 1: break
            else:
                while True:
                    x = bits(8); ln += x
                    if x != 255: break
            for i in range(ln): res[end - outn] = res[off - i]; outn += 1
        else: res[end - outn] = bits(8); outn += 1
    return bytes(res)


def files(path):
    """Yield (name, bytes) for every file in a CPK."""
    b = open(path, 'rb').read()
    h = utf(b, 0x10)[0]
    toc = h['TocOffset']
    add = min(toc, h.get('ContentOffset', toc))
    for r in utf(b, toc + 0x10):
        o = r['FileOffset'] + add
        d = b[o:o + r['FileSize']]
        yield (r['DirName'] + '/' if r.get('DirName') else '') + r['FileName'], lambda d=d: layla(d) if d[:8] == b'CRILAYLA' else d

def fnt(data):
    """BMFont text descriptor -> {glyph: (x, y, w, h)}; name is the character itself."""
    out = {}
    for l in data.decode('utf8', 'replace').splitlines():
        if l.startswith('char '):
            kv = dict(re.findall(r'(\w+)=(-?\d+)', l))
            c = chr(int(kv['id']))
            if c.strip() and int(kv['width']) > 0:
                out[c] = tuple(kv[k] for k in ('x', 'y', 'width', 'height'))
    return out

def main(packs):
    atlases, fonts = {}, {}
    for pk in packs:
        for name, data in files(pk):
            if name.endswith('.plist'):
                atlases[name[:-6] + '.png'] = data
            elif name.endswith('.fnt'):
                fonts[name[:-4] + '.png'] = data
    bad = 0
    for tex in sorted(fonts):
        try: g = fnt(fonts[tex]())
        except Exception as e:
            print(f'skip {tex}: {e}', file=sys.stderr); bad += 1; continue
        print('#' + tex)
        for c, (x, y, w, h) in sorted(g.items(), key=lambda i: (int(i[1][1]), int(i[1][0]))):
            print(x, y, w, h, c)
    for tex in sorted(atlases):
        try: fr = plistlib.loads(atlases[tex]()).get('frames')
        except Exception as e:
            print(f'skip {tex}: {e}', file=sys.stderr); bad += 1; continue
        if not isinstance(fr, dict): continue
        print('#' + tex)
        for name, f in sorted(fr.items()):
            r = f.get('frame') or f.get('textureRect')
            if not r: continue
            x, y, w, h = re.findall(r'-?\d+', r)[:4]
            if f.get('rotated') or f.get('textureRotated'): w, h = h, w
            print(x, y, w, h, name.removesuffix('.png'))
    if bad: sys.exit(f'{bad} file(s) failed to parse')

if __name__ == '__main__': main(sys.argv[1:])
