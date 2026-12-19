# Blueprint Detection – Custom HTTP & Webhook API Dokumentation

Diese Dokumentation beschreibt das JSON-Payload-Schema (Schema-Version `1`), das **CitizenLink** optional an konfigurierte **Custom HTTP / Orga-API**-Endpunkte und **Discord Webhooks** sendet, sobald im Star Citizen `Game.log` ein neuer Blueprint erkannt wird.

> [!NOTE]
> Der externe Versand ist **vollständig freiwillig (Opt-in)** und standardmäßig deaktiviert (`blueprints.api_enabled = false`). Alle konfigurierten URLs und Auth-Header werden lokal per **Windows DPAPI** in `%APPDATA%\CitizenLink\blueprint_secrets.cred` verschlüsselt gespeichert und landen niemals im Klartext in der `config.toml`.

---

## 1. Ablauf, Deduplizierung & Sicherheit

- **Erkennung:** CitizenLink wertet ausschließlich `<SHUDEvent_OnNotification> Added notification "Received Blueprint: <NAME>: " [<ID>]` aus dem `Game.log` aus. Queue-Dumps und `<UpdateNotificationItem>`-Meldungen werden ignoriert, sodass jeder Drop exakt einmal erfasst wird.
- **Kein Spam beim Start/Reload:** Beim initialen Einlesen einer bestehenden `Game.log` werden bereits enthaltene Blueprints zwar in den lokalen Verlauf (`%APPDATA%\CitizenLink\blueprints.json`) übernommen, aber **nicht** an externe APIs gesendet. Nur neu eintreffende Live-Ereignisse lösen einen Versand aus.
- **Transport & URL-Prüfung:**
  - **Discord Webhooks:** erfordern `https://`.
  - **Custom HTTP APIs:** erfordern `https://` — für lokale Entwicklung/Tests ist zusätzlich `http://localhost`, `http://127.0.0.1` und `http://[::1]` erlaubt.
- **HTTP-Request:**
  - Methode: `POST`
  - `Content-Type: application/json`
  - `User-Agent: CitizenLink`
  - Optional: `Authorization: <dein konfigurierter Header-Wert>` (z. B. `Bearer <token>` oder `ApiKey <key>`)
  - Timeouts: 6 s Connect, 10 s Read/Write
  - Erwartete Antwort: Jeder HTTP-`2xx`-Statuscode gilt als erfolgreich (`200 OK`, `201 Created`, `204 No Content`, …).

---

## 2. Custom HTTP API – Event `blueprint_received`

### 2.1 Vollständiges Beispiel-Payload (alle optionalen Felder aktiv)

```json
{
  "event": "blueprint_received",
  "schema_version": 1,
  "source": "CitizenLink",
  "is_test": false,
  "timestamp_utc": "2026-12-19T16:12:14.131Z",
  "blueprint_name": "Strata Helmet Levski Edition",
  "notification_id": 235,
  "player_name": "Weneg",
  "env": "LIVE",
  "build": "13459838",
  "system": "Nyx",
  "location": "Levski",
  "region": "EU",
  "shard": "pub_euw1b_13459838_042"
}
```

### 2.2 Minimales Beispiel-Payload (Datenschutz-Optionen deaktiviert)

Wenn in den Einstellungen *Spielername*, *System / Ort* und *Shard / Region* deaktiviert sind, werden diese Felder komplett weggelassen:

```json
{
  "event": "blueprint_received",
  "schema_version": 1,
  "source": "CitizenLink",
  "is_test": false,
  "timestamp_utc": "2026-12-19T16:20:42.370Z",
  "blueprint_name": "Strata Core Levski Edition",
  "notification_id": 240,
  "env": "LIVE",
  "build": "13459838"
}
```

### 2.3 Test-Event (`Test-Blueprint senden` in den Einstellungen)

Beim Klick auf **„Test-Blueprint senden“** wird derselbe Endpunkt mit `"is_test": true` aufgerufen, damit dein Server Test-Requests leicht erkennen und verwerfen oder markieren kann:

```json
{
  "event": "blueprint_received",
  "schema_version": 1,
  "source": "CitizenLink",
  "is_test": true,
  "timestamp_utc": "2026-12-19T20:15:00.123Z",
  "blueprint_name": "Strata Helmet Levski Edition",
  "notification_id": 235,
  "player_name": "CitizenLink-Test",
  "env": "LIVE",
  "build": "13459838",
  "system": "Nyx",
  "location": "Levski"
}
```

### 2.4 Feld-Referenz (`blueprint_received`)

| Feld | Typ | Optional | Gesteuert durch | Beschreibung |
| :--- | :--- | :---: | :--- | :--- |
| `event` | `string` | Nein | – | Immer `"blueprint_received"` |
| `schema_version` | `number` | Nein | – | Aktuell `1` |
| `source` | `string` | Nein | – | Immer `"CitizenLink"` |
| `is_test` | `boolean` | Nein | – | `true`, wenn über den Test-Button in den Einstellungen ausgelöst |
| `timestamp_utc` | `string` | Nein | – | ISO-8601 / RFC-3339 Zeitstempel (UTC) aus dem `Game.log` |
| `blueprint_name` | `string` | Nein | – | Bereinigter Anzeigename des Blueprints (ohne Präfix/abschließenden Doppelpunkt) |
| `notification_id` | `number` | Ja | – | Laufende Ingame-Notification-ID aus dem `Game.log` (z. B. `235`), sofern vorhanden |
| `player_name` | `string` | Ja | `include_player` | Ingame-Handle des Spielers (aus Live-Telemetrie oder `Game.log`) |
| `env` | `string` | Ja | – | Spielumgebung (`"LIVE"`, `"PTU"`, `"EPTU"`, `"TECH-PREVIEW"`) |
| `build` | `string` | Ja | – | Star Citizen Build-Nummer (z. B. `"13459838"`) |
| `system` | `string` | Ja | `include_location` | Aktuelles Sternensystem (z. B. `"Stanton"`, `"Pyro"`, `"Nyx"`) |
| `location` | `string` | Ja | `include_location` | Aktueller Ort / Planet / Station (aus Telemetrie oder `Game.log`) |
| `region` | `string` | Ja | `include_shard` | Server-Region (`"EU"`, `"US"`, `"ASIA"`, `"AUS"`) |
| `shard` | `string` | Ja | `include_shard` | Shard-Name bzw. Shard-ID |

> [!TIP]
> Optionale Felder werden im JSON weggelassen, wenn sie entweder per Datenschutz-Option deaktiviert sind oder zum Zeitpunkt des Drops nicht bekannt waren. Dein Empfänger sollte fehlende optionale Felder daher tolerant behandeln.

---

## 3. Discord Webhook – Beispiel-Payload

Für Endpunkte vom Typ **Discord Webhook** sendet CitizenLink ein fertiges Discord-Embed mit der Akzentfarbe `#4CC2FF` (`5030655`). Die Feldnamen richten sich nach der in CitizenLink gewählten Sprache (`de`, `en`, `fr`).

```json
{
  "username": "CitizenLink",
  "avatar_url": "https://raw.githubusercontent.com/syntafin/StarCitizen-RPC/main/images/app_icon.png",
  "content": "<@&123456789012345678>",
  "embeds": [
    {
      "title": "Blueprint erhalten",
      "color": 5030655,
      "fields": [
        {
          "name": "Blueprint",
          "value": "Strata Helmet Levski Edition",
          "inline": false
        },
        {
          "name": "Spieler",
          "value": "Weneg",
          "inline": true
        },
        {
          "name": "Umgebung",
          "value": "LIVE",
          "inline": true
        },
        {
          "name": "Ort",
          "value": "Nyx • Levski",
          "inline": false
        }
      ],
      "timestamp": "2026-12-19T16:12:14.131Z",
      "footer": {
        "text": "CitizenLink Blueprint Tracker"
      }
    }
  ]
}
```

- `"content"` wird nur mitgesendet, wenn im Endpunkt ein **Mention** (z. B. `<@&ROLE_ID>` oder `@here`) eingetragen wurde.
- Bei Test-Sendungen erhält der Titel das Präfix `[TEST] ` (z. B. `"[TEST] Blueprint erhalten"`).

---

## 4. Lokale Verlaufsdatei (`blueprints.json`)

Unabhängig von externen APIs speichert CitizenLink erkannte Blueprints lokal unter:

```text
%APPDATA%\CitizenLink\blueprints.json
```

Beispiel-Inhalt (JSON-Array, neueste Einträge zuerst, maximal 500 Einträge):

```json
[
  {
    "event_key": "2026-12-19T16:20:42.370Z|240|Strata Core Levski Edition",
    "name": "Strata Core Levski Edition",
    "timestamp_utc": "2026-12-19T16:20:42.370Z",
    "timestamp_unix": 1797697242,
    "notification_id": 240,
    "player_name": "Weneg",
    "env": "LIVE",
    "build": "13459838",
    "system": "Nyx",
    "location": "Levski",
    "raw_notification": "Received Blueprint: Strata Core Levski Edition: ",
    "api_dispatched": true
  }
]
```

---

## 5. Minimales Empfänger-Beispiel (Custom HTTP API)

### Node.js (Express)

```js
import express from "express";

const app = express();
app.use(express.json());

app.post("/api/blueprints", (req, res) => {
  if (req.headers.authorization !== `Bearer ${process.env.API_TOKEN}`) {
    return res.status(401).json({ error: "unauthorized" });
  }

  const { event, blueprint_name, player_name, timestamp_utc, is_test } = req.body;
  if (event !== "blueprint_received" || !blueprint_name) {
    return res.status(400).json({ error: "invalid payload" });
  }

  console.log(
    `[${is_test ? "TEST" : "LIVE"}] ${timestamp_utc} – ${player_name ?? "Unknown"} received: ${blueprint_name}`
  );
  res.status(200).json({ ok: true });
});

app.listen(3000);
```

### Python (FastAPI)

```python
from fastapi import FastAPI, Header, HTTPException
from pydantic import BaseModel

app = FastAPI()

class BlueprintPayload(BaseModel):
    event: str
    schema_version: int
    source: str
    is_test: bool = False
    timestamp_utc: str
    blueprint_name: str
    notification_id: int | None = None
    player_name: str | None = None
    env: str | None = None
    build: str | None = None
    system: str | None = None
    location: str | None = None
    region: str | None = None
    shard: str | None = None

@app.post("/api/blueprints")
def receive_blueprint(
    payload: BlueprintPayload,
    authorization: str | None = Header(default=None),
):
    if authorization != "Bearer SECRET_TOKEN":
        raise HTTPException(status_code=401, detail="Unauthorized")
    print(f"[{payload.timestamp_utc}] {payload.blueprint_name} (test={payload.is_test})")
    return {"ok": True}
```
