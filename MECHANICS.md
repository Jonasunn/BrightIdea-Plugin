# How BA connected talks to external displays (BrightSign players)

BA connected (BrightAuthor:connected 1.85.0) is an Electron app. The native
`BA connected.exe` is the stock Electron/Chromium shell; all player
communication lives in the JavaScript bundle inside `resources/app.asar` and in
the BrightScript files it installs on players (`static/*.brs`). The addresses
below are therefore file + module locations, not native function addresses.

## 1. Finding players (discovery)

| What | Value | Source |
|---|---|---|
| Method | mDNS / Bonjour browse | app.js module 39747 (bslwsc.js) `bsLwsBrowserStart` → `A.find({})` |
| Service type | `_http._tcp` | static/autoxml.brs, `service.AddReplace("type", "_http._tcp")` |
| Service name | contains `BRIGHTSIGN-LWS-SERVICE` | autoxml.brs offset 0x68bb; bslwsc.js const `y` |
| Port | 8080 | autoxml.brs `roHttpServer({ port: 8080 })` |
| TXT keys (all required) | `unitname`, `unitnamingmethod`, `functionality`, `serialnumber`; optional `unitdescription` | bslwsc.js function `S(e)` / `k(e)` |
| `functionality` | `content` or `status` (registry `nlws` = "c" / "s") | autoxml.brs lines 565-568, 690-694 |

Only players whose setup enabled "Local Web Server" advertise themselves. Our
app also lets the person type an IP address by hand.

## 2. Local Web Server (LWS), port 8080

Base URL `http://<ip>:8080`. Optional HTTP Digest credentials (`lwsUserName` /
`lwsPassword`, registry `nlwsu`/`nlwsp`).

| Route | Method | Auth | Returns | Source |
|---|---|---|---|---|
| `/v2/device/status` | GET | none | `{ "uptime": ... }` | autoxml.brs `PopulateDeviceStatusJson` |
| `/v2/device/configuration` | GET | LWS | model, family, activePresentation, autorunVersion, firmwareVersion, functionality, serialNumber, unitName, unitDescription, contentPort "8008", bsnActive | autoxml.brs `PopulateDeviceConfigurationJson` |
| `/v2/device/configuration/serialNumber` | GET | none | serial | autoxml.brs line 625 |
| `/GetID` | GET | none | XML `BrightSignID` (unitName, serialNumber, firmwareVersion...) | autoxml.brs `GetID` |
| `/SendUDP` | POST form | none | sends every form value as a UDP datagram from the player | autoxml.brs `SendUdpRest` |
| `/RestartScript` | GET | none | restarts the presentation script | autoxml.brs `RestartScript` |
| `/v2/snapshot`, `/v2/snapshot/history`, `/v2/publish*` | | LWS | screenshots and content publishing | bslwsc.js routes |

## 3. Diagnostic Web Server (DWS) REST API, port 80 — display control

The player runs the DWS on port 80 (`setupCommon.brs` `SetDWS`: `dwsAA["port"] = "80"`).
Password: the device serial number by default (`dwsPassword "§default"` →
`dwsAA["open"] = deviceSerial`), otherwise the password chosen at setup.
Authentication is HTTP Digest (the app's own digest code in bslwsc.js module
9131 supports MD5, SHA-256, SHA-512-256 and SHA-512 with `qop=auth`, `nc=0001`).

BA connected sends these routes through the BSN.cloud websocket relay
(`/v1/sendWsMessage`, module 20629); on the local network the same routes are
served at `http://<ip>/api/v1/...` (module 20629 `performDeviceOperation` builds
`<host>/api` + route). Route table from app.js module 8274
(file offset 0xbe7d2b):

| Feature | Route | Method | Body / result field | Source |
|---|---|---|---|---|
| All screen settings | `/v1/display-control` | GET | result: volume, brightness, contrast, idleStandbyTimeout, powerSetting, videoOutput, whiteBalance{red,green,blue}Balance, tvInfo | badwsui fetchAllDisplaySettings |
| Screen info | `/v1/display-control/info` | GET | | |
| Brightness | `/v1/display-control/brightness` | GET / PUT | `{ "brightness": n }` | setDisplayBrightness |
| Volume | `/v1/display-control/volume` | GET / PUT | `{ "volume": n }` | setDisplayVolume |
| Contrast | `/v1/display-control/contrast` | GET / PUT | `{ "contrast": n }` | setDisplayContrast |
| Power | `/v1/display-control/power-settings` | GET / PUT | `{ "setting": "on" \| "standby" }` | setDisplayPowerSetting, populatePowerSettingOptions |
| Input | `/v1/display-control/video-output` | GET / PUT | `{ "output": "HDMI1" (player) \| "HDMI2" (HDMI in) }` | populateVideoOutputOptions |
| Standby after idle | `/v1/display-control/standby-timeout` | GET / PUT | `{ "seconds": n }` | setDisplayIdleStandbyTimeout |
| White balance | `/v1/display-control/white-balance` | PUT | `{ redBalance, greenBalance, blueBalance }` | setDisplayWhiteBalance |
| Always on | `/v1/display-control/always-on` | PUT | `{ "enable": bool }` | setDisplayAlwaysOnEnabled |
| Reboot | `/v1/control/reboot` | PUT | `{}` (or `{ "autorun": "disable" }`) → result.success | rebootApi users |
| Screenshot | `/v1/snapshot` | POST | `{ "shouldCaptureFullResolution": false }` → result.remoteSnapshotThumbnail, filename, timestamp, width, height | remote snapshot thunk |
| Player info | `/v1/info` | GET | | infoApi |
| Health | `/v1/health` | GET | | healthApi |
| Time | `/v1/time` | GET | | timeApi |

Responses are wrapped as `{ "data": { "result": ... } }` (the app reads
`b.data.result`); our app also accepts a bare `{ "result": ... }`.

Reboot health check interval after reboot: 60000 ms (`u = 6e4` in the DWS UI
module).

## 4. UDP commands

Presentations listen on UDP port 5000 by default (`udpReceiverPort: 5e3`,
`udpDestinationPort: 5e3`, destination `255.255.255.255`, app.js sign
property defaults). A text datagram to that port triggers the matching UDP
event in the running presentation.

## 6. Signing in to the BrightSign account (BSN.cloud)

The original's sign-in is the `BsnSingleSignOn` class (app.js, keycloak-js 26.0.2)
configured from `config/bsConfigurator.manifest.json` → `keycloakConfiguration`.

| What | Value | Source |
|---|---|---|
| Sign-in server | `https://auth.bsn.cloud` | manifest `keycloakConfiguration.url` |
| Realm | `bsncloud` | manifest `keycloakConfiguration.realm` |
| Desktop client id | `baconnected-desktop` | manifest offset 0xc17 |
| Redirect address (desktop) | `bacon://sso` | app.js offset 0x1377e4e, `BsnSingleSignOn.redirectUri` |
| Flow | authorization code, `response_mode=query`, PKCE (keycloak-js default) | `initDesktop` / `signIn` options |
| Endpoints | `<url>/realms/<realm>/protocol/openid-connect/{auth,token,logout}` | keycloak-js `setupOidcEndoints` |
| Token refresh | `grant_type=refresh_token` at the token endpoint; original refreshes at half the token lifetime | `initClient` |
| API base | `https://api.bsn.cloud` + `/2022/06/REST/` | manifest `bsnDefaultUrl`, `bsnRestApiEndPoint` |
| Auth header | `Authorization: Bearer <token>` | `getAuthorizationToken` |
| Networks | `GET Self/Networks/` → `[{ name, ... }]` | `BsnSelfOperations.getNetworkList` |
| Open a network | `PUT Self/Session/Network/` body `{ "id": 0, "name": <network> }` | `sendNetworkSigninRequest` |
| Players | `GET Devices/?marker=..&pageSize=..` → `{ items, isTruncated, nextMarker }` | `BsnEnumerator.queryString`, `getNextBsnListSegment` |
| Player local IP | `status.network.interfaces[].ip[]` (CIDR, `/..` stripped) | device grid `getNetworkInfo` |

Our app shows BrightSign's own sign-in page in a small browser window (a second
copy of itself started with `--bsn-login`), catches the `bacon://sso?code=..`
address, and trades the code for tokens with PKCE. It does **not** use the
legacy password grant (`grant_type=password` with the embedded
`BrightAuthor:Connect` client secret), so no BrightSign client secret is in the
app and the password never passes through it. Tokens stay in memory only; the
chosen network name is remembered.

## 7. Controlling players on other networks (through BSN.cloud)

BA connected never talks to a player's DWS directly from its "remote DWS" screens: it
sends every request through BSN.cloud (app.js module 20629 `DwsConnector.sendWsMessage`,
module 5755 `fetchFromDevice`):

| What | Value | Source |
|---|---|---|
| Relay URL | `https://ws.bsn.cloud/rest` + `/v1/sendWsMessage?destinationType=player&destinationName=<serial>` | manifest `wsRestUrl`; module 20629 |
| Method | `PUT`, `Content-Type: application/json`, `Accept: application/json` | module 20629 |
| Auth | `Authorization: Bearer <token>` (`bsnGetSession().getAuthToken()`) | module 5755 |
| Destination | `{ type: "player", name: <serial> }` | module 5755 const `z` |
| Body | `{ route, method, data }` — the same routes as §3 (`/v1/display-control/...`, `/v1/control/reboot`, `/v1/snapshot`) | module 20629 |
| Answer | `{ data: { result } }` or `{ data: { error: { message } } }` | module 20629 |
| Snapshot wait | 60 000 ms | badwsui `timeout: 6e4` |

Our app decides per request: if the player answers on its local address it is
used directly; otherwise, when signed in and the serial is known, the request
goes through the relay (the player shows "Tengdur í gegnum BSN.cloud"). Players
from the account appear under `settings.name` / `settings.description`
(original's player grid). Restarting the presentation and UDP commands need the
local network, so they are disabled for players reached through BSN.cloud.

The sign-in is remembered between starts: only the refresh token is kept,
sealed with the Windows user's own key (DPAPI, `CryptProtectData`); signing out
removes it.

## 8. Content library, presentations and schedules (BSN.cloud)

All calls use the signed-in token (§6) against `https://api.bsn.cloud/2022/06/REST/`
after the network is opened (`PUT Self/Session/Network/`).

| Feature | Call | Source |
|---|---|---|
| Content list | `GET Content/?marker&pageSize` → items `{id, fileName, fileSize, mediaType, virtualPath, uploadDate}` | app.js `ContentApiPath = 'Content/'` |
| Delete content | `DELETE Content/<id>/` | `deleteBsnEntity` |
| Upload base | `https://api.bsn.cloud/Upload/2019/03/REST/` (`bsnDefaultUrl + "/Upload" + bsnUploadApiEndpoint`) | main.js `BsnUploadUrl` |
| Start upload | `POST Sessions/None/Uploads/`, Content-Type `application/vnd.bsn.start.content.upload.arguments.201701+json`, body `{sessionToken:null, uploadToken:null, fileName, virtualPath:"\\", mediaType, fileSize, fileLastModifiedDate, shA1Hash, fileThumb:null}` → `uploadToken`, `matchingFiles` | `BsnFileUploadItem.startUpload` |
| Same file already there | a `matchingFiles` entry with the same `virtualPath` → `DELETE .../Uploads/<token>/`, not sent again | `uploadFileMatchesExistingFile` |
| Chunks | `POST .../Uploads/<token>/Chunks/?offset=<n>`, `application/octet-stream`, 512 KiB each (`chunkSize = 1024*512`), up to 3 retries, one at a time | `uploadChunk`, `maxChunkRetries`, `maxConcurrentChunkUploads = 1` |
| Complete | `PUT .../Uploads/<token>/`, Content-Type `application/vnd.bsn.complete.content.upload.arguments.201701+json`, same body with `uploadToken` | `completeUpload` |
| File hash | SHA-1, lowercase hex | main.js `getFileSha1` (`digest("hex")`) |
| Media type | Image / Video / Audio / Font / Css / Text, else Auto | `getUploadMediaTypeForFile` |
| Presentations | `GET Presentations/` | `PresentationApiPath` |
| Groups | `GET Groups/Regular/` (+ `GET Groups/Regular/<id>/` for the full entity) | `RegularGroupApiPath` |
| Save schedule | group entity with a new `schedule` array → `PUT Groups/Regular/<id>/` | `BsPlayerGroupObject.update` → `updateRegularGroup` |
| Schedule entry | `{id:null, presentationId, presentationName, isRecurrent, interruptScheduling, eventDate (one-off only), startTime "HH:MM:SS", duration "HH:MM:SS" or "1.00:00:00" for a whole day, recurrenceStartDate, recurrenceEndDate (null = forever), daysOfWeek, creationDate:null, lastModifiedDate:null, expirationDate:null}` | `getBsnScheduleItemFromPresentationScheduleItem` |
| daysOfWeek | bitmask (bit 0 = Sunday): 127 `EveryDay`, 62 `EveryWeekday`, 65 `EveryWeekend`, 0 `None`, else `"Monday, Tuesday"` | function `p` beside it |
| Dates | JavaScript dates → ISO 8601 UTC; `startTime` from local hours | same |

### Folders in the content library

A folder is a Content item with `mediaType: "Folder"` (`bsnIsFolderContentEntity`);
its name is in `name` and its parent in `virtualPath` (`getBsAssetFolderItemFromBsn`).
Files carry their folder in `virtualPath` ("\" top, "\Myndir\" inside a folder).
The library shows one folder at a time with a breadcrumb; uploads go into the open
folder (`virtualPath` of the start-upload body).

### Editing a presentation's content

`GET Presentations/<id>/` → `files[]` `{id, path, type, name, size, hash, mediaType}`,
`projectFile`, `autoplayFile`, `groups[]` (`BsnPresentationOperations.getPresentationItem`).
The project (.bpfx) and autoplay files are plain JSON at their `path`
(`getStoredJsonFile` fetches them without a token).

Replacing a file (our editor): in both documents every object that names the old file
(`name`/`fileName`) and has no other network id gets the new name, network id, hash,
size and folder; plain strings equal to the old name are swapped too. Then the
presentation is published again as `publishPresentation` does: `PUT Presentations/<id>/`
with `status: "Published"`, `type`, `autorun`, `deviceModel`, `language`,
`screenSettings`, `projectFile` and `autoplayFile` as new files
(`{type:"New", name, body, transferEncoding:"none", size:0, lastModifiedDate, creationDate:null}`,
names `<name>.bpfx` and `autoplay-<name>.json`), thumbnail/resources/user-events kept
as `{type:"Stored", id}`, and `files[]` with the swapped entry
(`getPresentationFileFromAssetItem` shape). Only files of the same media type can be
swapped. Changing zones, order, timing or interactivity is not done here — BA connected
regenerates the autoplay file from the project for that (bs-autoplay-generator).

### Image display time

In the autoplay file an image is a state `{ name, imageItem: { fileName } }` and it moves on
through a transition `{ sourceMediaState: <state name>, userEvent: { name: "timeout",
data: { interval } } }`; the player waits `interval * 1000` ms (autoxml.brs `newTransition`,
`bsState.mstimeoutValue% = userEventData.interval * 1000`). The editor reads that interval
per image and writes the new value into every timeout leaving a state that shows the file; in
the project file the timer events (`mediaStateId` of the state with that name, `data.interval`)
get the same value. Then the presentation is published again as above.

### Thumbnails, preview and presentation player

Content items carry `thumbPath` (thumbnail) and `physicalPath` (the file), mapped by the
original to `thumbUrl` / `fileUrl` (getBsAssetMediaFileItemFromBsn); presentation files carry
`path`. Pictures are fetched without a token first (like getStoredJsonFile) and with the Bearer
token if storage asks; at most 6 downloads run at once, shrunk to 96/256 px for lists and tiles
and 1920 px for the preview window. Videos show their thumbnail; "Spila í Windows" downloads
the file to the temp folder and opens it in the computer's default player (no video decoder in
the app).

The player follows the busiest zone of the autoplay file: start at the playlist's
`initialMediaStateName`, then each state's transition `targetMediaState`; an image stays for its
timeout `interval`; items that move on at `mediaEnd` (videos, audio) are shown for 10 s in the
preview (**estimated** — the real length comes from the media file).

### Preview window (own window, local cache)

Previews no longer draw inside the main window: the files are saved once into
`%LOCALAPPDATA%\Skjastjorn\cache\<8-byte sha1 of the address>_<file name>` (downloaded to
`.part`, then renamed; reused next time), a page is written next to them, and a separate
window (`skjastjorn --viewer <page> <title>`, a WebView2 window like the sign-in window) shows
it. It is a normal Windows window, so it can be moved anywhere, also off the main window.
Pictures fit the window; videos and audio play with sound and controls (formats WebView2 can
decode, e.g. MP4/H.264); a presentation plays its main zone in order — pictures for their
timeout `interval`, videos to their end (`mediaEnd`) — with previous / pause / next and arrow
keys.

### Dragging into a presentation

The presentation editor has the content library beside it. Dropping a library file on a
row swaps it in (same media type only). Dropping a picture on the "➕" strip adds it at the
end of the busiest zone's loop: the autoplay file gets a copy of the last image state
(`name` = `<file>_skj`, `imageItem.fileName` = the file) and a timeout transition copied from
an existing one (`interval` = chosen seconds) to where the last state used to go, the last
state now going to it; `files[]` gets the file. The project (.bpfx) file is **not** given the
new state (estimated limitation): opening and saving that presentation again in BA connected
would leave the added picture out.

### Same-name uploads replace the old file

The original renames a clashing upload (`getNextTargetName` → "name (1).jpg"). As the person
asked, ours replaces instead: upload the new copy (if BSN.cloud refuses the same name, a
stand-in name `name_YYYYMMDD-HHMMSS.ext` is used), swap it into every presentation whose
`files[]` list the old content id (publish again), and remove the old copy only when all of
them succeeded. Players show the new file at their next content check (no "check now" route
was found in the code). Upload headers use the 201903 media types of the original's newer
upload client (`application/vnd.bsn.start.content.upload.arguments.201903+json`, ...).

"Spila alltaf" replaces the group's schedule with one all-day, every-day entry
(what the original's "always" recurrence produces). Designing new presentations
(zones, playlists, interactivity) is **not** in this version.

Dragging a presentation onto a screen ("Skjáir og kynningar"): BSN.cloud schedules
belong to screen groups, not single players, so the screen's group is taken from the
device entity (`settings.group.id` / `settings.group.name` in `Devices/`) and, after the
person confirms, the same "Spila alltaf" entry is saved on that group — every screen in
the group gets the presentation. The confirmation says so and names the group size.

Turning the picture 180° ("Snúa mynd um 180°"): the DWS screen configuration route
`/v1/video/screen/modes` (app.js module 8274 `screenModesApi`). GET returns
`result: [{ outputName, screenX, screenY, transform, enabled, videoMode }]` with
`transform` one of `normal`, `90`, `180`, `270` (autoxml.brs: "transform has options
normal, 90, 180 or 270"); the original's video tab PUTs the list back as
`{ "screenConfigs": [...] }` (setVideoModeAction). We PUT the same list with `transform`
set to `180` on enabled outputs, or back to `normal`. The player restarts to apply it.

Observed by the person: after that restart the picture was the right way up again. Reason
(autoxml.brs `newSign`): each time the presentation starts, the autorun takes
`GetScreenModes()`, sets every screen's `transform` from the presentation's
`screens[][].monitorOrientation` — only `portraitbottomleft` → `90`,
`portraitbottomright` → `270`, anything else → `normal` (no 180 exists in the
presentation format; MonitorOrientationType is Landscape / PortraitBottomLeft /
PortraitBottomRight / None) — then passes the list to each video-mode plugin
(`parseVideoModePlugin`: `meta.videoModePlugins[] {name, functionName}`, called with
`(videoModeInputs, bsp)`; an `roArray` result replaces the screen list) and calls
`SetScreenModes`. The original exposes this as presentation settings → Support content →
Video mode plugin; BSN presentations carry the .brs file in `autorunPlugins`
(type `Stored`, bsnAssetTypeToBsnPresentationFileType), and the autorun loads plugins via
`Library "autoplugins.brs"`.

So "Snúa mynd um 180°" now also (1) writes registry `skjastjorn/transform` on the player
(`PUT /v1/registry/skjastjorn/transform {value}` — route shape estimated from the DWS
`/v1/registry` routes), (2) adds Skjástjórn's own video-mode plugin
`skjastjorn_snuningur.brs` (function `skjastjornSnuningur`, uploaded to the library root
with media type Auto) to every presentation in the screen's group schedule and publishes
them again. The plugin sets `transform = "180"` when the registry says `180`, or, without
that key, when the screen was already turned 180° before the autorun reset it; otherwise it
returns "" and the presentation's own orientation stands. Unverified: that BSN.cloud builds
autoplugins.brs from `autorunPlugins` for the player, and the registry route.

The screen header shows the screen's group (`settings.group` from `Devices/`) and what that
group's schedule plays now (the entry `playing_now` picks, its `presentationName`).

Screen groups as tiles ("Skjáir og kynningar"): dropping a screen on a group's tile moves
it there the way the original's device list does (`handleMoveDevicesToGroup` →
`bsDlDmGetUpdatedDevicePayload(Replace, [settings, group, id], groupId)` →
`updateDeviceUsingPatch` → `PATCH {BsnUrl}Devices/<device id>/` with the JSON patch
`[{ "op": "replace", "path": "/settings/group/id", "value": <group id> }]`); the device id is
`Devices/` item `/id`. Dropping a presentation on a tile saves the same one all-day,
every-day entry on that group as "Spila alltaf". Unverified against the person's account.

Presentations on a timeline (ReelNotes' editor timeline): the timeline shows the autoplay
file's main loop (`play_sequence`, each item with its media state name). Saving
(`library::apply_timeline` / `save_timeline`) rewrites that loop: the states in the
timeline's order, each state's chain transition (`timeout` / `mediaEnd`) pointed at the
next and the last back to the first, `initialMediaStateName` = the first, a picture's
`userEvent.data.interval` = its seconds, states taken off the timeline removed with their
outgoing transitions (other transitions to them go to the first item), new items made as
copies of an existing state/transition of the same kind, a changed file swapped inside
that state only. New files are added to the presentation's `files` (type `Media`), media
files no longer used are dropped; non-media files (e.g. `autoplugins.brs`, type `Stored`,
which BSN.cloud lists in the presentation — seen in the person's screenshot) are kept.
Then PUT Presentations/<id>/ as before. The project file (bpfx) is only updated for files
replaced everywhere, so BA connected's own editor would still show the old order.

Players without display control (e.g. LS425): Kveikt/Biðstaða uses
`PUT /v1/video/hdmi/output/0/power-save {enabled}` (badwsui `enablePowerSaveAction`),
which turns the HDMI signal off so the screen goes to standby.

## 5. Estimated / not found in the code

- DWS user name: not present in the code (BA connected uses the cloud relay).
  Our app uses `admin` — **estimated** from BrightSign's public DWS docs; the
  person can change it.
- Brightness / volume / contrast range 0–100: **estimated** (the UI forwards
  whatever number is typed).
