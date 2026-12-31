# xTool Explorer — protocol & reverse-engineering notes

This is the working reference for how the tool talks to xTool machines, what every
command is, and **how each fact was established**. It exists so the behaviour can be
audited and extended without re-deriving everything.

Nothing here was taken on faith: every endpoint the tool uses is either (a) observed
in a machine's own service log, (b) documented by the `thecodingdad/ha-xtool`
community project (MIT), or (c) corroborated in xTool Studio's own application bundle.
Where a fact comes from only one of those, it says so.

---

## 1. Sources

| Source | What it gave us | Trust |
|---|---|---|
| **`thecodingdad/ha-xtool`** (MIT, Home Assistant integration) | The reverse-engineered WebSocket/REST protocol: framing, pairing, per-command request/response shapes, the autofocus sequence. | High — live-tested by that project against real hardware. |
| **A machine's own device log** (`log/host-service/host-service*.log` inside the diagnostic archive) | The definitive list of endpoints a given firmware actually serves: every call is logged as `instruction_handler: /v1/...`. | Highest — it is the machine telling us what it handled. |
| **xTool Studio `resources/app.asar`** | The Vue/Electron UI and xTool *cloud* API. Confirms high-level concepts (`device.autoFocus`, `changeMode({mode})`). | Medium — minified; the machine layer is not here. |
| **xTool Studio `resources/exts.zip` → per-device plugin** | **Authoritative wire definitions.** Each machine has a plugin (keyed by `ext.json`: `deviceCode → extId`); the GS009-CLASS-4 (F2 Ultra UV) plugin contains an `apis` table of `{name, url, method, data}` for every command. | Highest for payloads — it is the exact code Studio runs to drive this machine. |

**Takeaway on Studio:** `app.asar` is mostly the UI and the xTool *cloud* API
(`/v1/web/...`, `/v1/studio/...`, `/v1/oss/...`). The **machine** commands live in a
per-device plugin inside `resources/exts.zip`. `ext.json` maps each `deviceCode` to a
plugin folder; `GS009-CLASS-4/` (the F2 Ultra UV) holds `index.js` etc. with a literal
`apis` array — e.g. `{name:"startAutoFocus", url:"/v1/laser-head/focus/control",
method:"POST", data:{action:"auto_start"}}`. This is the definitive source for exact
paths, methods and bodies; the device log confirms which fire in practice.

---

## 2. Transports

Two firmware generations, auto-detected per machine:

| Firmware | Transport | Ports |
|---|---|---|
| **V2** ("platform") | TLS 1.2 WebSocket, JSON request/response | `28900` |
| **V1** ("classic") | HTTP REST, status over a WebSocket | `8080` main, `8087` firmware, `8329` camera |

- **TLS:** the machine presents a self-signed certificate; the tool accepts it (there is
  no CA to validate against on a LAN device). Only TLS 1.2 is offered by the F2 — noted,
  not a fault to fix here.
- **USB:** the machine appears at a fixed address (`201.234.3.1` or `172.25.3.1`) on a
  virtual NIC. USB pairs **without** the physical button; network needs the button once.
- **Discovery:** UDP multicast beacon; the tool also probes the fixed USB addresses.
- `find::check()` only ever connects to loopback, RFC1918 private, or the USB addresses.

---

## 3. Packet framing ("BABE") — V2

Every V2 message is wrapped in a 10-byte header + body:

```
0xBA 0xBE | len(3, big-endian) | type(1) | bodyCRC(2) | headerCRC(2) | body
```

- `type` `4` = JSON control; `type` `33` (`0x21`) = file-transfer. The high bit (`0x80`)
  on the type marks a reply/!calc frame.
- CRC is **CRC-16/ARC** (poly 0xA001, reflected). `bodyCRC` covers the body; `headerCRC`
  covers the first 8 header bytes.
- Implemented in `src/wire.rs` (`crc16`, `encode`, `decode`); unit-tested.

### JSON control envelope (body of a type-4 frame)

```json
{ "type":"request", "method":"POST", "url":"/v1/...", "params":{...},
  "data":{...}, "timestamp":<ms>, "transactionId":<int>, "sessionToken":"<if paired>" }
```

Replies echo `transactionId` and carry `{ "code":0, "msg":"ok", "data":{...} }`.
`code 0` = success; `-3` = wrong/!supported action for this peripheral; `-7` /
file-not-found = nothing cached. Sent by `Conn::ask()` in `src/machine.rs`.

---

## 4. Pairing & tokens

1. Open the WS channel (`function=instruction`).
2. **Parity handshake** — `/v1/user/parity` with the fixed guest identity
   `userID: "mk-guest"`, `userKey: "bWFrZWJsb2NrLXh0b29s"`, plus a `token`:
   - a **per-machine permanent token** the device issued on first pair, if we have one, or
   - empty, which makes the machine enter `P_SECURE_CONFIRM` and wait ~15 s for the
     physical button (`/v1/user/auth-status` is polled until `TOKEN_AUTHORIZED`).
3. On success the machine returns a `sessionToken` used for the rest of the connection.

**Where tokens live:**
- On the **machine**: `/config/device_tokens.dat` (seen in the device log's file-transfer
  traffic). This is why a machine remembers a computer.
- On the **PC**: xTool Studio caches them in its IndexedDB/LevelDB under
  `%APPDATA%\xTool Studio` (and `xTool Creative Space` / `xcs`). `src/studio.rs` reads
  those LevelDB files and extracts 32-char uppercase-hex tokens, so the tool can reuse
  Studio's existing pairing and skip the button. Tokens are shown on-screen for debug
  **but never written into any export** (`src/share.rs::tidy` strips them).

---

## 5. File transfer

A separate channel (`function=file_stream`) sharing the connection `id`. Binary frames:

- `FILE_REQUEST` opcode `1`: `{offset(5), window(3)}` — a sliding window pull.
- `FILE_DATA` opcode `129` (`0x81`): `{offset(5), chunk}`.
- The control side first calls `PUT /v1/filetransfer/download {filetype,filename,
  digesttype:1,channel,packetsize}`, which returns `filesize` + MD5; the tool pulls
  windows until complete and verifies the MD5, then `/v1/filetransfer/finish`.

Used read-only for: camera snaps (`/tmp/main_<ts>.jpg`), the job file's picture and details
(`/userdata/tmp.xf`, see section 8), plain G-code jobs (`/userdata/tmp.gcode`) and framing path (`/userdata/tmpFrame.gcode`), and the device
log archive. Implemented in `src/camera.rs` + `download_file` in `src/machine.rs`.

---

## 6. Command catalogue

The full list lives in `src/machines.json` (≈104 paths across 20 machines) and is the
source of truth. Reads are grouped (Machine, Hardware, Ink, …). Highlights:

- **Identity / status:** `/v1/device/machineInfo`, `/v1/platform/device/machine-info`,
  `/v1/device/runtime-infos` (mode/state), `/v1/device/statistics` (job totals),
  `/v1/device/uv-laser` (UV module), `/v1/platform/device/capabilities`.
- **Ink / printhead:** `/v1/project/inkjet/*` (ink-volume, ink-status, info, cap-status,
  params, offset), `/v1/project/printhead/*`, `/v1/project/device/ink-tank`.
- **Hardware:** `/v1/project/device/coordinate` (head position), `temp-humity`,
  `peripheral-status` (doors/lid/filter), `fill-light`, `power-on-duration`.
- **Network:** `/v1/platform/wifi/connected-info`, `/v1/wifi/interfaces`.

### Reads vs writes — the safety line

The tool is **read-only** except for three deliberate writes, all idle-gated and
confirmed in the UI:

| Write | Endpoint(s) | Why it's allowed |
|---|---|---|
| Screen wake/sleep | `POST /v1/display/control {action}` | Cosmetic; no motion. |
| Safe write test | reads a setting, writes the **same value** back | Proves write access without changing anything. |
| **Autofocus** | see §7 | Manufacturer-intended, measured move; no coordinates sent. |

### Endpoints the tool will NEVER send

Confirmed present in the device log but deliberately excluded because they fire the
laser or move axes under our control:

`/v1/laser` (fire), `/v1/parts/control` + `/v1/cnc/cmd` (axis motion),
`/v1/laser-head/focus/control {action:"goTo"}` (move head to a Z we choose),
`/v1/device/upgrade-mode` (firmware), `/v1/processing/{frame-replace,inner-engrave,
upload/config}` (start/alter a job). The what-if fuzzer that once listed these has been
removed.

---

## 7. Autofocus (the one motion command the tool issues)

**Sequence** — taken verbatim from the GS009-CLASS-4 plugin's `apis` table
(`modeSwitch`, `startAutoFocus`), which is exactly what Studio sends:

1. `PUT  /v1/device/mode             {"mode":"P_AUTOFOCUS"}`  (`modeSwitch`; its
   `transformRequest` maps `{state}` → `{mode}`). **Note the method is PUT, not POST** —
   reading the plugin caught this; an earlier draft used POST.
2. `POST /v1/laser-head/focus/control {"action":"auto_start"}`  (`startAutoFocus`)

The machine then **measures the material and sets its own focus height**, and returns to
idle by itself. No coordinates are sent, so this cannot drive the head to an arbitrary
position — the move is bounded by the firmware's own focus routine.

**Stop** (`stopAutoFocus`): `POST /v1/laser-head/focus/control {"action":"auto_stop"}` —
cancels a focus in progress. Implemented as `autofocus_stop()` / `POST /api/autofocus/stop`;
allowed whenever connected (the point is to interrupt), so it is not idle-gated.

**Related, not implemented:**
- `GET /v1/laser-head/focus/parameter` (`getFocusInfo`) — *reads* the focus height. Safe;
  a candidate future read. (`PUT` on the same path, `setFocusInfo`, is a write.)
- `focus/control {action:"goTo", z:<thickness+6>, stopFirst:1}` — moves the head to a Z we
  choose. **Not implemented** (arbitrary motion).

**Gating:** `ready_target()` refuses unless connected and idle — `is_busy()` treats
working/framing/paused/measuring/`autofocus`/error as busy, matching how Studio refuses
its own focus button. The UI also confirms before sending. Implemented as
`App::autofocus()` in `src/machine.rs`, route `POST /api/autofocus`.

Observed work-mode strings (from the device log): `P_IDLE`, `P_WORKING`, `P_WORK`,
`P_AUTOFOCUS`, `P_SECURE_CONFIRM`, `P_WORK_DONE`, `P_SLEEP`, `P_RECOVER`.

---

## 8. The job picture, progress and alarms (Live tab, v0.18)

**Correction:** earlier versions of this file said the machine stores no preview image.
That was wrong. The F2 Ultra UV keeps the job as **`/userdata/tmp.xf`**, not `tmp.gcode`
(which is why pulling `tmp.gcode` answers `-7`), and the picture is inside it.

### The `.xf` job file
A plain **tar archive**. Contents, in this order (`createTarFile` in the GS009-CLASS-4
plugin's `index.js`; search it for `motion.bgcode`):

| Entry | What it is |
|---|---|
| `preview.jpg` | 200 x 200 picture of the design. The machine's screen shows this one. |
| `border.gcode` | Framing outline, text. Left out for some inner-engraving jobs. |
| `motion.bgcode` | The toolpath, binary, often 10 MB or more (`motion.gcode` on machines without `bin` in `gcodeFormat`). |
| `description.json` | `{mode, light, create_time, axis, time}`. `time` is Studio's estimate in seconds, as text. It is left out when Studio has no estimate. |

Cross-checked against the device log: for a 6250-byte picture it says the toolpath starts
at offset 8704, and for an 8786-byte one at 11264. Both match this layout exactly.

- Studio uploads it as `{fileType:1, fileName:"tmp.xf"}`; type 1 is `/userdata/`. When a job
  is loaded the machine also links it as `/userdata/last.xf`.
- The app reads it with the normal file download (section 5), but asks only for the start and the end,
  about 40 KB, and skips the toolpath (`src/xf.rs`). A partial read has no MD5 to check, so
  the tar checksums and the picture's first bytes are checked instead.
- Reading does not remove the file. The log shows downloads from `/userdata` being closed
  only; just the `/tmp` camera photos are deleted after sending.
- **It is never read automatically while a job runs.** Opening a file makes the machine
  compute an MD5 of all of it, and that is untested mid-job. The app asks first.

### Progress
- `GET /v1/processing/progress` answers `{time}` on the F2 (0 when idle). ha-xtool polls the
  same address during jobs and treats it as elapsed seconds. **There is no percentage.**
- Percent = elapsed / `description.json` `time`. This is the same sum the machine's own screen
  does: its log shows `machine process:60` at 510 s into an 840 s job.
- While connected, the app asks for `runtime-infos` every 5 s, plus `progress` if a job is running.
  It stops while the machine sleeps.

### Messages the machine sends (from the device log, real jobs)
`data` is `{info, level, module, type}`. In order, for one job:

| Address | module / type | info |
|---|---|---|
| `/work/mode` | `STATUS_CONTROLLER` / `MODE_CHANGE` | `{mode:"P_WORK", taskId, timeUse:0}`: loaded, waiting for the button |
| `/work/mode` | same | `{mode:"P_WORKING", taskId, ...}` |
| `/device/status` | `STATUS_CONTROLLER` / `WORK_STARTED` | `"working"` |
| `/work/result` | `WORK_RESULT` / `WORK_FINISHED` | `{result:"success", taskId, timeUse:882}` (seconds) |
| `/device/status` | `STATUS_CONTROLLER` / `WORK_FINISHED` | `"working"` |
| `/work/mode` | `STATUS_CONTROLLER` / `MODE_CHANGE` | `{mode:"P_WORK_DONE", ...}` |

**Framing also says `P_WORKING`**, but with an empty `taskId`, and `info` is `"framing"`.
`WORK_PAUSED` and `WORK_STOPED` (their spelling) are in the plugin but not in the log.

### Alarms
From `socketInfo` in the same plugin. `level` is `fatal`, `error`, `warning` or `notice`;
only the first three are alarms. Modules: `FIRE_RECOGNITION`, `LASER_HEAD` (`TMP_HIGH`,
`ELEMENT_ABNORMAL`), `MOTOR_DRIVER`, `MOTOR_ALL`, `BOARDS`, `CAMERA`, `GYRO_SENSOR`
(`MACHINE_TILTED`). `*_RECOVER` messages are good news: the F2 sends `TMP_RECOVER` at start-up.
`EMERGENCY_STOP` (`VOLTAGE_TRIGGER` / `RESUME`) is from ha-xtool. Alarms that are on now are
also in `runtime-infos` as `curAlarmInfo.alarm`.

### What is and isn't proven
- **From real F2 records:** the message order and contents, the file's name, layout and offsets,
  and the percentage sum.
- **Only tested on a simulated F2:** reading `tmp.xf` over the network, the live view, alarms.
- **Unknown:** what a pause looks like, whether reading the file mid-job is harmless, and whether Studio
  and this app can stay connected together (ha-xtool says Studio can knock it off).
- **X1:** followed by its mode changes only (`WorkReady`, `WorkPlay`, `WorkPause`, `Idle`). No picture or
  time left, and it gives no "finished" message, so the pop-up just says the job is no longer running.
- Code: `src/job.rs` (job and alarms), `src/xf.rs` (job file), `src/notify.rs` (pop-ups).

---

## 8a. The `.xs` project file (Test grid, v0.21)

Learned from a project saved by Studio 1.12.8 for the F2 Ultra UV, and from Studio's own code. `src/grid.rs` writes one.

It's a zip file:

| File | What it holds |
| --- | --- |
| `.format` | `v2` |
| `meta/persistence-meta.json` | the format version |
| `project.json` | ids, name, versions, and the active canvas and device |
| `profiles.json` | the default settings for each way of processing (`VECTOR_CUTTING`, `FILL_VECTOR_ENGRAVING` and so on) |
| `canvases/<id>.json` | layers: `layerData["#colour"] = {name, order, visible}` |
| `canvases/<id>/displays-0.json` | the shapes, in millimetres |
| `devices/device-GS009-CLASS-4-1.json` | the laser settings, under `processing.<canvas>.modes.LASER_PLANE` |
| `resources/project-cover.png` | the thumbnail |

**Settings for one shape:** a `binding` joins a shape's id (`displayIds`) to a profile and a `patch`. The patch's `overrides` hold that shape's `power`, `speed`, `repeat` (passes), `frequency` and, for engraving, `density` (lines per cm). Studio also writes an empty "shadow" binding for each other way of processing the shape.

**Placing shapes:** `RECT` uses `x` and `y`. `PATH` also has `dPath` (SVG path data) and `fillRule`. Studio puts the top left corner of the path's bounds at `x`, `y`, whatever numbers are in `dPath`. With `x` and `y` at 0, it lands in the canvas corner.

**Order:** `pathPlanning: "custom"` with `isProcessByLayer: true` runs one layer at a time. Studio's own text says "From top to bottom", and its layer list shows the highest `order` at the top. So the lettering has the highest number, then scored logos (cut tags only), then the cells, then the cut-out line (the hole and the tag's edge). Scored logos have their own layer because a cell can drop out, and move, once its edge is cut.

**Scoring:** a line engraving is `VECTOR_ENGRAVING`, which marks along a path without filling it. Its speed limits come from the same `tuner.json` form and differ from both filled engraving and cutting on some lasers (`score` in `src/grid_machines.json`). Every logo gets the same power and speed, and one pass. The frequency and air assist stay at Studio's own starting values.

**Limits in the F2 Ultra UV plugin:** speed 2 to 15000 mm/s, frequency 40 to 150 kHz, passes up to 1000 for engraving and 10000 for cutting, 1 to 800 lines per cm. The app allows up to 100 passes.

**What Studio's own test grid can compare:** for this laser, any two of power, speed, passes and frequency, plus lines per cm for filled engraving. The app offers the same. When engraving is set to dots instead of lines, Studio swaps speed and lines per cm for dot duration and DPI, and photos use those too. The app doesn't make dot or photo grids. Defocus, scan angle and delay per line can be set for a shape, but Studio's grid doesn't compare them. Found in the plugin's `index.js`: search for `ParamTest` and `lines_per_cm`.

**Every machine (`src/grid_machines.json`):** each laser plugin in `exts.zip` has `meta/tuner/tuner.json`, which describes Studio's settings form for that machine: each setting's default and limits, the conditions that change them, which ones are on show, and (`persist`) which ones a project keeps. `tools/grid_machines.py` works those out for flat material and writes `src/grid_machines.json`. **Check:** for the F2 Ultra UV it gives the same settings as a project that Studio 1.12.8 saved, apart from one dot-mode default (`dotDuration`) that line engraving doesn't use. It leaves out `laserPowerCode` and `laserSourceCode`, because Studio doesn't save them.

How a project says which laser to use:

- **X1, M2, M1 Ultra, P3:** `laser` in each shape's settings, such as `55@co2`, `laser_blue_10W`, `laser_10W` or `RED_LASER`.
- **F1, F1 Ultra, F2, F2 Ultra, Retail Marker:** `processingLightSource`, `blue` or `red`.
- **D1, D1 Pro, S1, M1:** only the `power` list in the device file. A guess, from the S1 sample and the form's `laserPowerCode`.

Other differences: the P3 has no `LASER_PLANE`, and uses `LIFTING_PLATFORM_PROCESS`. The F2 Ultra's MOPA laser calls its frequency `mopaFrequency`. Both MOPA limits are for a 200 ns pulse, which every tag uses. Studio won't cut with the F1's infrared laser, so its tag's cut-out line uses the blue one. The MetalFab is left out: it cuts sheet metal in a fixture, and has no flat engraving.

| Machine | Laser | Engrave mm/s | Cut mm/s | Most lines per cm | Frequency | Air assist |
| --- | --- | --- | --- | --- | --- | --- |
| F2 Ultra UV (`GS009-CLASS-4`) | 5W UV | 2 to 15000 | 2 to 15000 | 800 | 40 to 150 kHz | none |
| F2 Ultra UV (Class 1) (`GS009-CLASS-1`) | 5W UV | 2 to 15000 | 2 to 15000 | 800 | 40 to 150 kHz | none |
| F2 Ultra (`GS004-CLASS-4`) | 40W Blue | 2 to 15000 | 2 to 15000 | 800 | none | none |
| F2 Ultra (`GS004-CLASS-4`) | 60W MOPA | 2 to 15000 | 2 to 15000 | 800 | 1 to 1000 kHz | none |
| F2 Ultra Single (`GS007-CLASS-4`) | 60W MOPA | 2 to 15000 | 2 to 15000 | 800 | 1 to 1000 kHz | none |
| F2 (`GS006`) | 15W Blue | 2 to 6000 | 2 to 6000 | 800 | none | none |
| F2 (`GS006`) | 5W IR | 2 to 6000 | 2 to 6000 | 800 | none | none |
| F1 Ultra (`GS002`) | 20W Blue | 2 to 10000 | 2 to 8000 | 800 | none | none |
| F1 Ultra (`GS002`) | 20W Fiber | 2 to 10000 | 2 to 8000 | 800 | 30 to 60 kHz, engraving only | none |
| F1 Ultra V2 (`GS003`) | 20W Blue | 2 to 10000 | 2 to 8000 | 800 | none | none |
| F1 Ultra V2 (`GS003`) | 20W Fiber | 2 to 10000 | 2 to 8000 | 800 | 30 to 60 kHz, engraving only | none |
| F1 (`MF1`) | 10W Blue | 2 to 4000 | 2 to 20 | 300 | none | none |
| F1 (`MF1`) | 2W IR | 2 to 4000 | not allowed | 300 | none | none |
| F1 Lite (`GS005`) | 10W Blue | 2 to 4000 | 2 to 20 | 300 | none | none |
| X1 (`JS001`) | 55W CO2 | 1 to 600 | 1 to 300 | 300 | none | 0 to 100% |
| X1 (`JS001`) | 20W Blue | 2 to 6000 | 2 to 600 | 800 | none | none |
| X1 (`JS001`) | 5W UV | 2 to 6000 | 2 to 600 | 800 | 40 to 150 kHz | none |
| X1 (`JS001`) | 30W Fiber | 2 to 6000 | 2 to 600 | 800 | 40 to 60 kHz | none |
| X1 (`JS001`) | 60W MOPA | 2 to 6000 | 2 to 600 | 800 | 1 to 1000 kHz | none |
| P3 (`ZY015`) | 80W CO2 | 1 to 1200 | 1 to 300 | 300 | none | 10 to 100% |
| P3 (`ZY015`) | 5W IR | 1 to 1000 | 1 to 300 | 300 | none | 10 to 100% |
| P2S (`ZY013`) | 55W CO2 | 1 to 600 | 1 to 250 | 300 | none | 10 to 100% |
| P2 (`MP2`) | 55W CO2 | 1 to 600 | 1 to 250 | 300 | none | 30 to 100% |
| Laserbox (P1) (`MLR`) | 40W CO2 | 1 to 330 | 1 to 80 | 300 | none | none |
| M2 (`JS002`) | 10W Blue | 1 to 600 | 1 to 300 | 300 | none | none |
| M2 (`JS002`) | 20W Blue | 1 to 600 | 1 to 300 | 300 | none | none |
| M2 (`JS002`) | 40W Blue | 1 to 600 | 1 to 300 | 300 | none | none |
| M2 (`JS002`) | 3W IR | 1 to 600 | 1 to 300 | 300 | none | none |
| M1 Ultra (`ZH009`) | 10W Blue | 1 to 400 | 1 to 300 | 300 | none | none |
| M1 Ultra (`ZH009`) | 20W Blue | 1 to 400 | 1 to 300 | 300 | none | none |
| M1 (`MLM`) | 5W Blue | 1 to 250 | 1 to 160 | 300 | none | none |
| M1 (`MLM`) | 10W Blue | 1 to 250 | 1 to 160 | 300 | none | none |
| S1 (`MD2`) | 10W Blue | 1 to 400 | 1 to 300 | 300 | none | none |
| S1 (`MD2`) | 20W Blue | 1 to 400 | 1 to 300 | 300 | none | none |
| S1 (`MD2`) | 40W Blue | 1 to 400 | 1 to 300 | 300 | none | none |
| S1 (`MD2`) | 2W IR | 1 to 400 | 1 to 300 | 300 | none | none |
| D1 Pro 2.0 (`MDP2`) | 5W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro 2.0 (`MDP2`) | 10W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro 2.0 (`MDP2`) | 20W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro 2.0 (`MDP2`) | 40W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro 2.0 (`MDP2`) | 2W IR | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro (`MDP`) | 5W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro (`MDP`) | 10W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro (`MDP`) | 20W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro (`MDP`) | 40W Blue | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 Pro (`MDP`) | 2W IR | 1 to 400 | 1 to 20 | 300 | none | none |
| D1 (`MD1`) | 5W Blue | 1 to 180 | 1 to 20 | 300 | none | none |
| D1 (`MD1`) | 10W Blue | 1 to 180 | 1 to 20 | 300 | none | none |
| D1 (`MD1`) | 20W Blue | 1 to 180 | 1 to 20 | 300 | none | none |
| D1 (`MD1`) | 2W IR | 1 to 180 | 1 to 20 | 300 | none | none |
| Retail Marker (`GS008`) | 20W Blue | 2 to 10000 | 2 to 8000 | 800 | none | none |
| Retail Marker (`GS008`) | 20W Fiber | 2 to 10000 | 2 to 8000 | 800 | 30 to 60 kHz, engraving only | none |

**Air assist (`airPump`):** the table shows where Studio lets a job set it. New shapes start with one value for engraving and one for cutting (25 and 100 on the X1). Studio's test grid doesn't compare it, so the app uses one value for every test shape.

**Starting numbers** come from xTool's sample projects for 3 mm basswood ply on the X1 (CO2 and blue), P2S, P3 (engraving), M2 10W and S1 10W. The rest are guesses. They're in `tools/grid_machines.py`.

**Proven:** F2 Ultra UV files in this format opened in Studio 1.12.8, with every shape in place and the plain squares that the app made then showing their own power, speed and passes. **Not proven:** a file for any other machine in Studio, the frequency and lines per cm shown by Studio, honeycomb cells and scored logos in Studio, the order the layers really run in, and running a tag on a machine.

**After a Studio update:** run `python tools/grid_machines.py "<xTool Studio folder>/resources/exts.zip"`, and look at what changed before you build.

**To look again:** save a small project in Studio, rename the `.xs` to `.zip` and open it. For limits, read the plugin's `tuner.json`.

## 8b. The `.mxs` material file (Materials, v0.27)

Studio's Materials page imports and exports these. The layout below comes from 23 files that
were made for Studio 1.9.11, and from Studio's own code (1.12.8): in `app.asar`, look
in `.vite/renderer/shell/static/js/main.*.js` for `fromMxsMaterial`, `toMxsMaterial`,
`planLocalImport`, `classifyImportDoc` and `validateProcessParam`, and in
`.vite/build/app-*.js` for `mxs.pack` and `mxs.unpack`.

It's a zip:

- `manifest.json`: `formatVersion` 1, `minStudioVersion`, `studioVersion`, `exportedAt` (ms) and
  `exportSource`, a list with `type` "material", `dir` "materials", `entry` "material.json" and a
  `snapshot` of the material ids as text.
- `materials/material.json`: `_exportedFrom` ("atomm" or "local_material"), `_exportedAt` (seconds) and
  `materials`. Each has `materialId`, `name`, `category`, `thickness`, `color`, `brandSupplier`,
  `remark`, `precautionCodes` and `paraSettings`.
- Pictures, if any, under `materials/images/<materialId>/`. This app doesn't read or write them.

One entry in `paraSettings` is one setting:

| Field | What it holds |
| --- | --- |
| `deviceCode` | The machine, such as `GS009-CLASS-4` |
| `laserPowerCode`, `laserSourceCode` | Watts, and `blue`, `red` (IR, fibre and MOPA), `uv` or `co2` |
| `processingModeCode` | The same mode as in a `.xs` file, such as `LASER_PLANE` |
| `processingTypeCode` | `FILL_VECTOR_ENGRAVING`, `VECTOR_ENGRAVING`, `VECTOR_CUTTING` or `BITMAP_ENGRAVING` |
| `rawData` | The numbers Studio really uses: `power`, `speed`, `repeat`, `density`, `frequency` and so on |

The same numbers also sit beside `rawData`, but Studio's import only reads `rawData`.

**Ids matter.** Studio matches a material by `relatedId` or `materialId`, and a setting by `relatedId`
or `id`. The same ids update what's there, and new ones are added. So this app keeps the ids of
anything imported. For its own, a setting gets a random number, and a material gets a number
worked out from its name, thickness, brand and colour, so separate files for one material join up. Both
stay under 2^53, the largest whole number JavaScript holds exactly.

**Verified:** all 23 files import, and come out again with the same fields and settings.
**Not yet tried:** opening an exported file in Studio. **Guesses:** the `category` names other than
"Plastic", which is the only one seen in a file, and the `laserSourceCode` for lasers other than UV,
which was worked out from the names in each machine's plugin.

The person's own results are in `<user folder>/xTool Explorer/materials.json`, with `test-grids.json`
and `backups/` beside it. `src/library.rs` reads and writes them.

## 9. How the endpoint list was validated

1. Extracted every `instruction_handler: /v1/...` path from a real F2 Ultra UV's
   `host-service` logs (~99 distinct endpoints).
2. Diffed against `machines.json` (hyphen-aware — the log truncates nothing, but a naive
   regex does).
3. Result: the catalogue already covers every **readable** endpoint. The only uncovered
   ones are the motion/write/firmware commands in §6, plus two near-duplicate reads
   (`device/mode`, `processing/state`) intentionally left out.

## 9a. GS009-CLASS-4 plugin endpoint set (authoritative)

Every `/v1/...` the F2 Ultra UV plugin references. Reads are safe; the rest move the
machine or change firmware and are **not** sent by this tool.

- **Reads:** `device/machineInfo`, `device/runtime-infos`, `device/statistics`,
  `device/uv-laser`, `device/alarms`, `device/configs`, `device/operate-log`,
  `laser-head/parameter`, `laser-head/focus/parameter` (focus height),
  `processing/{state,progress,worktime}`, `peripheral/param`, `motion_control/paramter`,
  `net/wifi_signal_strength`, `wifi/{connected-ssid,interfaces,ap-list}`,
  `camera`, `camera/snap`, `camera/fire-record`.
- **Writes / motion / firmware (excluded):** `device/mode` (except our gated autofocus),
  `display/control` (our screen wake/sleep), `laser-head/focus/control` (autofocus only),
  `laser-head/focus/parameter` PUT, `cnc/cmd`, `parts/firmware/upgrade`,
  `device/upgrade-mode`, `ircut`, `wifi/credentials`, `camera/fire-record/clear`,
  `processing/{batch,powerResume,frame/replace,inner-engrave,upload/config}`,
  `device/bind`.
- **File transfer:** `filetransfer/{download,finish,upload}`, `log`, `log/tar`.

**New safe reads this plugin revealed** (not yet in `machines.json`, candidates to add):
`device/operate-log` (operation history), `wifi/connected-ssid` (current network),
`net/wifi_signal_strength`, `laser-head/focus/parameter` (focus height).

## 9b. V1-firmware machines (not yet usable — need a second transport)

The older machines do **not** use the V2 TLS-WebSocket protocol this app speaks. Their
Studio plugins drive them over a different transport entirely, so their commands cannot
be reached by `Conn::ask()` as-is. Captured here for when/if a V1 transport is built.

| Family | Transport | Read-ish commands seen in the plugin |
|---|---|---|
| D1 / D1 Pro / D1 Pro 2.0 | M-code over WebSocket (+ some HTTP) | `/getmachinetype`, `/getlaserpowertype`, `/progress`, `/cnc/data`, `/system`, `/ping` |
| M1 | HTTP REST :8080 | `/getmachinetype`, `/getmode`, `/getconfig`, `/getfilllight`, `/getlaserpowertype`, `/getpurifiercontinue`, `/cnc/status`, `/cnc/data`, `/system` |
| P1 (Laserbox) | HTTP REST :8080 | `/getmachinetype`, `/getmode`, `/getconfig`, `/getfilllight`, `/getlaserpower`, `/getpurifiercheck`, `/config/get`, `/cnc/status`, `/system` |
| P2 | HTTP REST :8080 | `/device/machineInfo`, `/device/runningStatus`, `/device/workingInfo`, `/config/get`, `/dev/operateRecord`, `/net/ifconfig`, `/net/get_ap_list`, `/system` |
| C1 (DQ003) | HTTP REST :8080 | `/status` |
| S1 | M-code command stream over WebSocket | reads are issued as M-codes, not REST paths — a separate, larger job |

**What using these would take:** a second transport in `net.rs` — a plain HTTP client on
port 8080 for the REST families (no BABE framing, no `/v1/` prefix, different or no
pairing), plus a `transport` abstraction so `scan()` can drive either. The S1 needs an
M-code layer on top of that. None of it can be validated without the corresponding
machine on hand, so it is intentionally left unbuilt; the command surface above is the
head start.

## 10. Machine identity (F2 Ultra UV)

From `oem/` in the diagnostic archive — generic identity, not secrets:
`devicecode GS009-CLASS-4` (a Class-4 UV laser), plus SKU and machine-type strings.
The per-machine token and serial are **kept on the owner's disk and never printed**.

---

## 11. Where everything lives (so you can revisit)

Every fact in this document was pulled from one of these. Paths are for
Windows: `%LOCALAPPDATA%` and `%APPDATA%` point to your own user folder.

### xTool Studio install — `%LOCALAPPDATA%\Programs\xTool Studio\`
- `resources\ext.json` — the **machine manifest**: one entry per machine with
  `deviceCode`, `extId`, `name`. This is the map from a machine's code to its plugin
  folder. ~47 KB, plain JSON, readable directly.
- `resources\exts.zip` — **the per-machine plugins** (~480 MB). Inside, one folder per
  machine named by `extId` (e.g. `GS009-CLASS-4/`). Each has `index.js` (+ a few more
  `.js`) containing the **`apis` table** — the authoritative list of
  `{name, url, method, data}` for every command that machine understands. This is the
  single best source for exact paths, methods and request bodies.
- `resources\app.asar` — the Electron UI and the xTool **cloud** API (~372 MB). Good for
  confirming a concept exists (`device.autoFocus`, `changeMode`), not for machine wire
  payloads (those are in the plugins above).
- `resources\langs.zip` — UI translations (every label in many languages), if you ever
  want nicer human labels than the humanised API names.
- `resources\tools\`, `app.asar.unpacked\` — helper binaries and native modules; not
  needed for the protocol.

### Studio's saved pairing tokens — `%APPDATA%\xTool Studio\`
- An IndexedDB / LevelDB store holds the 32-char uppercase-hex pairing token per machine.
  `src/studio.rs` reads it; the app's **Tools → Get token from xTool Studio** button surfaces it. Close
  Studio first — it locks these files while running.

### The machine's own diagnostic archive (a `.tar.gz`)
Pull it from the app (**Tools → Machine log**) or from xTool support. Inside:
- `log/host-service/host-service*.log` — **the machine's API server log**: every call is
  `instruction_handler: /v1/...`. This is the definitive list of what a given firmware
  actually serves.
- `log/syslog/…` — kernel/system logs.
- `log/focus_images/…` — the camera shots from the last autofocus.
- `oem/` — identity (`devicecode.txt`, `machinesku.txt`, `machinetype.txt`),
  `device_tokens.dat` (the machine's copy of paired tokens), and calibration JSON.

### Reference projects (web)
- `github.com/thecodingdad/ha-xtool` (MIT) — the reverse-engineered protocol this tool is
  based on. PR **#70** covers F2 Ultra UV focus/autofocus specifically.
- `github.com/Pixelplanet/Xtool-Camera-Bridge` — independent notes on the TLS-WS framing.

### This repo's own artifacts
- `plugin_reads.json` — the raw sweep output: per-machine GET read paths + labels, as
  pulled from the plugins. The starting point if you re-run the sweep.
- `machines.json` — the live catalogue the app compiles in.

## 12. How to look a thing up (recipes)

**"What does the machine actually serve?"** → open a device-log archive, then
`grep -aoE '/v1/[A-Za-z0-9_/-]+' log/host-service/*.log | sort | uniq -c | sort -rn`.

**"What's the exact command (path, method, body) for X on machine Y?"**
1. In `ext.json`, find Y's `extId` (e.g. F2 Ultra UV → `GS009-CLASS-4`).
2. Extract that folder's `.js` from `exts.zip`.
3. Search for the action by name — the `apis` table entries look like
   `{name:"startAutoFocus",url:"/v1/laser-head/focus/control",method:"POST",data:{action:"auto_start"}}`.
   The `data` field is the request body; `method` tells read (GET) from write (PUT/POST).

**"Does this read need a body?"** → if the api entry has a `data:{…}` it does. If the
body is all literals you can send it; if it references variables (e.g. `params:Zm`) it
can't be reconstructed from the bundle and that read is best left out.

**"Get my pairing token"** → app's **Tools → Get token from xTool Studio**, or read Studio's LevelDB under
`%APPDATA%\xTool Studio` (close Studio first).

**"Add a machine or command to the app"** → edit `machines.json` (`machines` maps a code
to command sets; `reads` lists each command). Only plain reads are accepted — the
`BLOCKED` list in `src/catalog.rs` refuses anything that looks like a write, and a read's
`action` must be read-only (`get`/`query`/…).

**"Re-run the whole sweep after a Studio update"** → re-extract `exts.zip` per-machine
`apis` tables (see `plugin_reads.json` for the shape), diff against `machines.json`, add
new read paths. Studio updates can add machines or endpoints, so this is worth repeating
when a major Studio version lands.

**Transports, at a glance:** V2 machines → TLS WebSocket on `28900` (what this app
speaks). V1 machines → HTTP REST on `8080` (D1 family, M1, P1, P2, C1) or an M-code
WebSocket stream (S1, D1) — see §9b; the app does not speak these yet.
