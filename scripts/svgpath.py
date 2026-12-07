"""SVG path data -> absolute M/L/C/Z commands (arcs and quadratics as cubics).

Used by gen-icons.py so the Swift side draws icons with only move/line/cubic/close. Checked by
rendering every vendored icon both ways (identical pixels at 256 px).
"""
import math
import re

_TOKEN = re.compile(r"[MmLlHhVvCcSsQqTtAaZz]|[-+]?(?:\d*\.\d+|\d+\.?)(?:[eE][-+]?\d+)?")
_ARGS = {"M": 2, "L": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "T": 2, "A": 7, "Z": 0}


def _tokens(d):
    pos = 0
    out = []
    for m in _TOKEN.finditer(d):
        gap = d[pos:m.start()]
        if gap.strip(" ,\t\r\n"):
            raise ValueError(f"unexpected {gap!r} in path data")
        out.append(m.group(0))
        pos = m.end()
    if d[pos:].strip(" ,\t\r\n"):
        raise ValueError("trailing path data")
    return out


def _arc(x1, y1, rx, ry, phi, large, sweep, x2, y2):
    """Endpoint arc -> cubic segments (SVG implementation notes, F.6)."""
    if (x1, y1) == (x2, y2):
        return []
    if rx == 0 or ry == 0:
        return [("L", x2, y2)]
    rx, ry = abs(rx), abs(ry)
    p = math.radians(phi)
    cp, sp = math.cos(p), math.sin(p)
    dx, dy = (x1 - x2) / 2, (y1 - y2) / 2
    x1p, y1p = cp * dx + sp * dy, -sp * dx + cp * dy
    lam = (x1p / rx) ** 2 + (y1p / ry) ** 2
    if lam > 1:
        s = math.sqrt(lam)
        rx, ry = rx * s, ry * s
    num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    co = math.sqrt(max(0.0, num / den)) if den else 0.0
    if large == sweep:
        co = -co
    cxp, cyp = co * rx * y1p / ry, -co * ry * x1p / rx
    cx = cp * cxp - sp * cyp + (x1 + x2) / 2
    cy = sp * cxp + cp * cyp + (y1 + y2) / 2

    def ang(ux, uy, vx, vy):
        a = math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
        return a

    t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if not sweep and dt > 0:
        dt -= 2 * math.pi
    elif sweep and dt < 0:
        dt += 2 * math.pi
    n = max(1, math.ceil(abs(dt) / (math.pi / 2) - 1e-9))
    step = dt / n
    k = 4 / 3 * math.tan(step / 4)
    out = []
    t = t1
    for _ in range(n):
        c1, s1 = math.cos(t), math.sin(t)
        c2, s2 = math.cos(t + step), math.sin(t + step)

        def pt(x, y):
            return cx + cp * x * rx - sp * y * ry, cy + sp * x * rx + cp * y * ry

        a = pt(c1 - k * s1, s1 + k * c1)
        b = pt(c2 + k * s2, s2 - k * c2)
        e = pt(c2, s2)
        out.append(("C", a[0], a[1], b[0], b[1], e[0], e[1]))
        t += step
    # Land exactly on the endpoint.
    last = out[-1]
    out[-1] = last[:5] + (x2, y2)
    return out


def normalise(d):
    """A list of ("M", x, y) / ("L", x, y) / ("C", x1, y1, x2, y2, x, y) / ("Z",)."""
    toks = _tokens(d)
    out = []
    i = 0
    cmd = None
    x = y = sx = sy = 0.0
    lc = None  # last control point for S/T
    lq = None
    while i < len(toks):
        t = toks[i]
        if t.isalpha():
            cmd = t
            i += 1
            if cmd in "Zz":
                out.append(("Z",))
                x, y = sx, sy
                lc = lq = None
                continue
        elif cmd is None:
            raise ValueError("path data doesn't start with a command")
        up = cmd.upper()
        rel = cmd.islower()
        n = _ARGS[up]
        if up == "A":
            # rx ry rotation large-arc sweep x y. A flag is one character, 0 or 1, and may be
            # written without a separator before the next number ("01", "11.5"): split it off.
            vals = []
            while len(vals) < 7:
                if i >= len(toks):
                    raise ValueError("an arc needs 7 numbers")
                tok = toks[i]
                if len(vals) in (3, 4):
                    if tok[0] not in "01":
                        raise ValueError(f"arc flag {tok!r}")
                    vals.append(float(tok[0]))
                    if len(tok) > 1:
                        toks[i] = tok[1:]
                    else:
                        i += 1
                    continue
                vals.append(float(tok))
                i += 1
        else:
            vals = [float(v) for v in toks[i:i + n]]
            if len(vals) < n:
                raise ValueError(f"{cmd} needs {n} numbers")
            i += n
        if up == "M":
            nx, ny = (x + vals[0], y + vals[1]) if rel else vals
            out.append(("M", nx, ny))
            x, y = sx, sy = nx, ny
            cmd = "l" if rel else "L"  # following pairs are lines
            lc = lq = None
        elif up == "L":
            nx, ny = (x + vals[0], y + vals[1]) if rel else vals
            out.append(("L", nx, ny))
            x, y = nx, ny
            lc = lq = None
        elif up == "H":
            x = x + vals[0] if rel else vals[0]
            out.append(("L", x, y))
            lc = lq = None
        elif up == "V":
            y = y + vals[0] if rel else vals[0]
            out.append(("L", x, y))
            lc = lq = None
        elif up == "C":
            v = [vals[j] + (x if j % 2 == 0 else y) for j in range(6)] if rel else vals
            out.append(("C", *v))
            lc = (v[2], v[3])
            x, y = v[4], v[5]
            lq = None
        elif up == "S":
            v = [vals[j] + (x if j % 2 == 0 else y) for j in range(4)] if rel else vals
            c1 = (2 * x - lc[0], 2 * y - lc[1]) if lc else (x, y)
            out.append(("C", c1[0], c1[1], *v))
            lc = (v[0], v[1])
            x, y = v[2], v[3]
            lq = None
        elif up in ("Q", "T"):
            if up == "Q":
                v = [vals[j] + (x if j % 2 == 0 else y) for j in range(4)] if rel else vals
                q = (v[0], v[1])
                e = (v[2], v[3])
            else:
                e = (x + vals[0], y + vals[1]) if rel else tuple(vals)
                q = (2 * x - lq[0], 2 * y - lq[1]) if lq else (x, y)
            c1 = (x + 2 / 3 * (q[0] - x), y + 2 / 3 * (q[1] - y))
            c2 = (e[0] + 2 / 3 * (q[0] - e[0]), e[1] + 2 / 3 * (q[1] - e[1]))
            out.append(("C", *c1, *c2, *e))
            lq = q
            lc = None
            x, y = e
        elif up == "A":
            rx, ry, phi, large, sweep, ex, ey = vals
            if rel:
                ex, ey = x + ex, y + ey
            out += _arc(x, y, rx, ry, phi, bool(large), bool(sweep), ex, ey)
            x, y = ex, ey
            lc = lq = None
    return out
