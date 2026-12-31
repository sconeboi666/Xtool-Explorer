"""Writes src/grid_machines.json: what the Test grid screen knows about each laser machine.

xTool Studio's plugins each carry a description of their own settings form, in
meta/tuner/tuner.json. It holds every setting's default and limits, and the conditions that
change them. This works those conditions out for each machine and laser. Run it again after a
big Studio update, then read the difference before you keep it:

    python tools/grid_machines.py "path to xTool Studio/resources/exts.zip"
"""
import json
import pathlib
import sys
import zipfile

LINE, FILL, CUT = "VECTOR_ENGRAVING", "FILL_VECTOR_ENGRAVING", "VECTOR_CUTTING"
BLUE, RED = {"processingLightSource": "blue"}, {"processingLightSource": "red"}


def sized(*watts):
    """Machines where the laser is only known by its power."""
    return [(f"{w}W {'IR' if w == 2 else 'Blue'}", w, {"laserPowerCode": w}) for w in watts]


# Name in this app, plugin folder, where the tag's corner goes on the canvas, and the lasers:
# name, power, and the settings that choose it. The place keeps the tag inside the work area.
MACHINES = [
    ("F2 Ultra UV", "GS009-CLASS-4", (66, 48), [("5W UV", 5, {})]),
    ("F2 Ultra UV (Class 1)", "GS009-CLASS-1", (66, 48), [("5W UV", 5, {})]),
    ("F2 Ultra", "GS004-CLASS-4", (76, 58), [("40W Blue", 40, BLUE), ("60W MOPA", 60, RED)]),
    ("F2 Ultra Single", "GS007-CLASS-4", (76, 58), [("60W MOPA", 60, {})]),
    ("F2", "GS006", (23.5, 5.5), [("15W Blue", 15, BLUE), ("5W IR", 5, RED)]),
    ("F1 Ultra", "F1Ultra", (76, 58), [("20W Blue", 20, BLUE), ("20W Fiber", 20, RED)]),
    ("F1 Ultra V2", "GS003", (76, 58), [("20W Blue", 20, BLUE), ("20W Fiber", 20, RED)]),
    ("F1", "F1", (23.5, 5.5), [("10W Blue", 10, BLUE), ("2W IR", 2, RED)]),
    ("F1 Lite", "GS005", (23.5, 5.5), [("10W Blue", 10, {})]),
    ("X1", "X1", (250, 100), [
        ("55W CO2", 55, {"laser": "55@co2"}), ("20W Blue", 20, {"laser": "20@blue"}), ("5W UV", 5, {"laser": "5@uv"}),
        ("30W Fiber", 30, {"laser": "30@red"}), ("60W MOPA", 60, {"laser": "60@red"})]),
    ("P3", "P3", (423, 150), [("80W CO2", 80, {"laser": "LASER"}), ("5W IR", 5, {"laser": "RED_LASER"})]),
    ("P2S", "P2S", (266, 100), [("55W CO2", 55, {})]),
    ("P2", "P2", (266, 100), [("55W CO2", 55, {})]),
    ("Laserbox (P1)", "P1", (200, 90), [("40W CO2", 40, {})]),
    ("M2", "JS002", (170, 100), [
        ("10W Blue", 10, {"laser": "laser_blue_10W"}), ("20W Blue", 20, {"laser": "laser_blue_20W"}),
        ("40W Blue", 40, {"laser": "laser_blue_40W"}), ("3W IR", 3, {"laser": "laser_red_3W"})]),
    ("M1 Ultra", "M1Ultra", (110, 90), [("10W Blue", 10, {"laser": "laser_10W"}), ("20W Blue", 20, {"laser": "laser_20W"})]),
    ("M1", "M1", (120, 90), sized(5, 10)),
    ("S1", "S1", (215, 100), sized(10, 20, 40, 2)),
    ("D1 Pro 2.0", "D1Pro 2.0", (170, 100), sized(5, 10, 20, 40, 2)),
    ("D1 Pro", "D1Pro", (170, 100), sized(5, 10, 20, 40, 2)),
    ("D1", "D1", (170, 100), sized(5, 10, 20, 2)),
    ("Retail Marker", "GS008", (76, 58), [("20W Blue", 20, BLUE), ("20W Fiber", 20, RED)]),
]

# What projects saved by Studio itself had on top, or different, for these two machines: more
# ways of doing a shape, and more settings for the whole job.
EMPTY = ("perimeter", "diameter", "focalLen", "focalLength", "distance", "thickness")
SEEN = {
    "F2 Ultra UV": (["COLOR_FILL_ENGRAVE", "INNER_THREE_D"], dict.fromkeys(EMPTY), {}),
    "X1": (["INK_PRINT"], {
        **dict.fromkeys(EMPTY), "lineSpacing": 0.025, "glbModel": None, "fanGear": 3, "purifierGear": 2, "purifierV3Gear": 40,
        "backpackPurifierGear": 100, "ap2miniPurifierGear": 0, "precautionCodes": [],
        "xcsUsed": ["glbModel", "purifierV3Gear", "backpackPurifierGear", "ap2miniPurifierGear"],
    }, {"powerCutoffType": "FIX_VALUE"}),
}

# Starting numbers, for engraving then cutting. Each is (value, first, last) for power and speed,
# then passes, then lines per cm. xTool's own sample projects have settings for 3 mm basswood ply
# on the lasers marked "ply", and these are near those. All the others are guesses.
START = {
    ("X1", "55W CO2"): ((15, 10, 35), (250, 500, 100), 1, 120, (100, 50, 100), (35, 60, 10), 1),  # ply
    ("X1", "20W Blue"): ((60, 10, 60), (500, 3000, 500), 1, 100, (100, 50, 100), (20, 60, 10), 3),  # ply
    ("P2S", "55W CO2"): ((15, 10, 35), (400, 500, 100), 1, 100, (60, 50, 100), (27, 60, 10), 1),  # ply
    ("P3", "80W CO2"): ((20, 10, 35), (600, 800, 200), 1, 100, (60, 50, 100), (30, 60, 10), 1),  # ply, engraving only
    ("M2", "10W Blue"): ((77, 50, 100), (200, 300, 100), 1, 100, (100, 50, 100), (6, 12, 2), 1),  # ply
    ("S1", "10W Blue"): ((80, 50, 100), (200, 300, 100), 1, 100, (100, 50, 100), (5, 12, 2), 1),  # ply
}
# Machines whose head moves on rails are slow. The others steer the beam with mirrors.
RAILS = {"P3", "P2S", "P2", "Laserbox (P1)", "M2", "M1 Ultra", "M1", "S1", "D1 Pro 2.0", "D1 Pro", "D1"}
RAILS_GUESS = {
    "CO2": ((15, 10, 35), (300, 500, 100), 1, 100, (80, 50, 100), (20, 60, 10), 1),
    "IR": ((100, 50, 100), (100, 150, 50), 1, 100, (100, 50, 100), (3, 6, 1), 1),
    5: ((100, 50, 100), (100, 150, 50), 1, 100, (100, 50, 100), (3, 6, 1), 1),
    10: ((80, 50, 100), (200, 300, 100), 1, 100, (100, 50, 100), (5, 12, 2), 1),
    20: ((50, 20, 70), (200, 300, 100), 1, 100, (100, 50, 100), (8, 20, 4), 1),
    40: ((30, 10, 60), (250, 400, 100), 1, 100, (100, 50, 100), (14, 30, 5), 1),
}
MIRRORS_GUESS = {
    "Blue": ((60, 10, 60), (500, 3000, 500), 1, 100, (100, 50, 100), (20, 60, 10), 3),
    "small": ((80, 50, 100), (400, 1000, 200), 1, 100, (100, 50, 100), (5, 12, 2), 1),
    "other": ((30, 10, 60), (1000, 3000, 500), 1, 300, (100, 50, 100), (300, 500, 100), 5),
}


def met(when, get):
    if "all" in when:
        return all(met(w, get) for w in when["all"])
    if "any" in when:
        return any(met(w, get) for w in when["any"])
    if "not" in when:
        return not met(when["not"], get)
    if "expr" in when:
        return False  # Only used to hide the power ramp, which stays off.
    value = get(when["field"])
    for test, want in when.items():
        if test == "field":
            continue
        good = {"eq": lambda: value == want, "ne": lambda: value != want, "in": lambda: value in want}[test]()
        if not good:
            return False
    return True


class Form:
    def __init__(self, tuner, mode, chosen):
        self.t, self.mode, self.chosen = tuner, mode, {**chosen, "mode": mode}

    def field(self, name, kind):
        f = dict(self.t["fields"].get(name, {}))
        for o in f.pop("overrides", []):
            if met(o["when"], lambda n: self.value(n, kind)):
                f.update(o["then"])
        return f

    def value(self, name, kind):
        if name == "processingType":
            return kind
        return self.chosen[name] if name in self.chosen else self.field(name, kind).get("default")

    def settings(self, kind):
        # Studio works these two out itself, and doesn't save them.
        skip = {"laserPowerCode", "laserSourceCode"}
        return {k: self.value(k, kind) for k in self.t["persist"]["byType"][kind] if k not in skip}

    def data(self):
        return {x["name"]: self.value(x["name"], None) for x in self.t["layout"]["modes"][self.mode]}

    def shown(self, kind):
        names = set()

        def walk(items):
            for x in items:
                visible = x.get("visible", True)
                for o in x.get("overrides", []):
                    if met(o["when"], lambda n: self.value(n, kind)):
                        visible = o["then"].get("visible", visible)
                if visible:
                    walk(x["fields"]) if "fields" in x else names.add(x["name"])

        walk(self.t["layout"]["types"][kind])
        return names

    def limits(self, name, kind):
        """None when Studio doesn't offer the setting."""
        if name not in self.shown(kind) or name not in self.t["persist"]["byType"][kind]:
            return None
        f = self.field(name, kind)
        return [f["min"], f["max"]] if "min" in f and "max" in f else None

    def can(self, kind):
        """Studio greys out a laser that can't do a job."""
        light = self.value("processingLightSource", kind)
        options = self.field("processingLightSource", kind).get("options", [])
        return not any(o.get("disabled") and o["value"] == light for o in options)


def start(machine, laser, watts, found):
    s = START.get((machine, laser))
    kind = laser.split()[1]
    if not s and machine in RAILS:
        s = RAILS_GUESS.get(kind) or RAILS_GUESS[watts]
    if not s:
        s = MIRRORS_GUESS["Blue" if kind == "Blue" and watts > 10 else "small" if watts in (2, 10) else "other"]
    out = []
    for cut in (0, 1):
        power, speed, passes = (s[4], s[5], s[6]) if cut else s[:3]
        (low, high), most = found["speed"][cut], found["passes"][cut]
        speed = [max(low, min(high, v)) for v in speed]
        label, outline = found["speed"][0][1], found["speed"][1][1]
        label = min(label, max(s[1][0], 3000 if machine.startswith("F2 Ultra UV") else 0))
        outline = min(outline, max(s[5][0], 3000 if machine.startswith("F2 Ultra UV") else 0))
        tries = [2, 12] if passes == 5 and most >= 12 else [1, 6]
        f = found["frequency"][cut]
        usual = found["usual"]
        if f:
            top = min(f[1], 140 if f[1] <= 150 else 215)
            low = 65 if f[0] < 30 else f[0]
            pulses = [usual, low, top]
        else:
            pulses = [0, 0, 0]
        lines = [s[3], 50, 300] if s[3] < 300 else [300, 100, 600]
        air = found["airStart"][cut] if found["air"] else 0
        out.append([1, label, 1, outline, 1, *power, *speed, passes, *tries, *pulses, *lines, air, 1, min(label, found["score"][1])])
    return out


def laser(machine, name, watts, tuner, mode, chosen):
    form = Form(tuner, mode, chosen)
    # Studio won't cut with every laser. There, the outline is left to the machine's other one.
    cuts = form.can(CUT)
    cutter = form if cuts else Form(tuner, mode, {**chosen, **BLUE})
    forms = {FILL: form, CUT: cutter}
    both = lambda name: [forms[k].limits(name, k) for k in (FILL, CUT)]
    pulse = "mopaFrequency" if "mopaFrequency" in tuner["fields"] else "frequency"
    air = form.limits("airPump", FILL)
    found = {
        "speed": both("speed"), "passes": [min(100, x[1]) for x in both("repeat")], "lines": form.limits("density", FILL)[1],
        "score": form.limits("speed", LINE), "frequency": both(pulse), "frequencyKey": pulse, "usual": (form.value(pulse, FILL) or 0) if form.limits(pulse, FILL) else 0, "air": air,
        "airStart": [form.value("airPump", FILL) or 0, form.value("airPump", CUT) or 0], "cuts": cuts,
    }
    profiles = {k: forms.get(k, form).settings(k) for k in (LINE, FILL, CUT)}
    more, _, cut = SEEN.get(machine, ([], {}, {}))
    profiles[CUT].update(cut)
    profiles.update({k: form.settings(k) for k in more})
    return {"name": name, **found, "start": start(machine, name, watts, found), "profiles": profiles}


def main():
    z = zipfile.ZipFile(sys.argv[1])
    config = json.loads(z.read("manifest.json"))["extensions"]
    machines = []
    for name, ext, place, lasers in MACHINES:
        tuner = json.loads(z.read(f"{ext}/meta/tuner/tuner.json"))
        mode = "LASER_PLANE" if "LASER_PLANE" in tuner["modes"] else "LIFTING_PLATFORM_PROCESS"
        code = tuner["deviceCode"]
        about = config[ext]["config"]
        power = about["defaultPower"]
        power = [p for p in power if p] if isinstance(power, list) and not about.get("hasMultiPower") else None
        found = []
        for title, watts, chosen in lasers:
            x = laser(name, title, watts, tuner, mode, chosen)
            x["power"] = power or [watts]
            found.append(x)
        machines.append({
            "name": name, "mode": mode, "place": place, "version": config[ext]["version"],
            "device": {"id": f"{code}-1", "deviceCode": code, "extId": ext, "extName": tuner["name"]},
            "data": {**Form(tuner, mode, lasers[0][2]).data(), **SEEN.get(name, ([], {}, {}))[1]}, "lasers": found,
        })
    # One machine and one laser to a line, so that a change is easy to see.
    text = "[\n"
    for i, m in enumerate(machines):
        lasers = m.pop("lasers")
        text += json.dumps(m)[:-1] + ', "lasers": [\n  ' + ",\n  ".join(json.dumps(x) for x in lasers)
        text += "\n]}" + ("," if i + 1 < len(machines) else "") + "\n"
    out = pathlib.Path(__file__).parent.parent / "src" / "grid_machines.json"
    out.write_text(text + "]\n", encoding="utf-8", newline="\n")


main()
