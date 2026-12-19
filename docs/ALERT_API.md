# Downed Alerts – Custom HTTP & Webhook API Dokumentation

Diese Dokumentation beschreibt das JSON-Payload-Schema (Schema-Version `1`), das **Star Citizen Presence** an konfigurierte **Custom HTTP / Orga-API**-Endpunkte sendet, sowie das Verhalten bei **Discord Webhooks**.

---

## 1. Übersicht der Events

Jeder `POST`-Request an einen Custom-HTTP-Endpunkt enthält `Content-Type: application/json` und optional den konfigurierten `Authorization`-Header (z. B. `Bearer <token>`).

Es gibt zwei Event-Typen (identifiziert über das Feld `"event"`):

| Event | Wann wird es gesendet? | Zweck |
| :--- | :--- | :--- |
| `downed_alert` | Der Spieler bestätigt im Downed-Popup das Senden eines Notrufs (oder klickt in den Einstellungen auf „Test senden“). | Neuen Notruf / Embed / Ticket erstellen |
| `downed_resolved` | Der zuvor gemeldete Spieler wechselt von `Incapacitated` zu `Dead` (gestorben/Respawn) oder `Alive` (wiederbelebt). | Bestehende Meldung anhand von `alert_id` entfernen oder mit Hinweis aktualisieren |

---

## 2. Event: `downed_alert`

### Beispiel-Payload

```json
{
  "schema_version": 1,
  "event": "downed_alert",
  "alert_id": "sos_19b34a2c8f1_1",
  "timestamp_utc": "2026-12-19T04:15:32.412Z",
  "is_test": false,
  "player_name": "CmdrNova",
  "env": "LIVE",
  "region": "EU",
  "shard": "pub_euw1b_042",
  "system": "Stanton",
  "location_hierarchy": [
    "Stanton",
    "Crusader",
    "Yela",
    "Jumptown"
  ],
  "location_display": "Stanton • Crusader • Yela • Jumptown",
  "jurisdiction": "Crusader",
  "armistice_zone": false,
  "locomotion": "on_foot",
  "vehicle": "Anvil Carrack",
  "crime_stat": 2,
  "environment": {
    "breathable_atmosphere": false,
    "external_temperature_c": -62.0,
    "ambient_radiation": 0.1,
    "low_oxygen": true
  },
  "contract": {
    "title": "Clear Criminal Nest",
    "giver_name": "Crusader Security",
    "current_objective": "Neutralize remaining hostiles (4/10)",
    "objectives_completed": 4,
    "objectives_total": 10
  },
  "threat_tags": [
    "pvp_hostiles",
    "no_oxygen"
  ],
  "note": "2 Spieler am Wrack, Schiff steht 300m nördlich"
}
```

### Feld-Referenz (`downed_alert`)

| Feld | Typ | Optional / Nullable | Beschreibung |
| :--- | :--- | :--- | :--- |
| `schema_version` | `number` | Nein (`1`) | Version des Payload-Schemas |
| `event` | `string` | Nein (`"downed_alert"`) | Event-Kennung |
| `alert_id` | `string` | Nein | Eindeutige ID dieses Notrufs (für Korrelation mit `downed_resolved`) |
| `timestamp_utc` | `string` | Nein | ISO-8601 / RFC-3339 Zeitstempel (UTC) |
| `is_test` | `boolean` | Nein | `true`, wenn der Request über den Test-Button in den Einstellungen ausgelöst wurde |
| `player_name` | `string \| null` | Ja | Ingame-Handle des Spielers |
| `env` | `string \| null` | Ja | Spielumgebung (`"LIVE"`, `"PTU"`, `"EPTU"`, `"TECH-PREVIEW"`) |
| `region` | `string \| null` | Ja | Server-Region (`"EU"`, `"US"`, `"ASIA"`, `"AUS"`) – nur wenn „Shard/Region mitsenden“ aktiv |
| `shard` | `string \| null` | Ja | Shard-Name bzw. Shard-ID – nur wenn „Shard/Region mitsenden“ aktiv |
| `system` | `string \| null` | Ja | Sternensystem (z. B. `"Stanton"`, `"Pyro"`) |
| `location_hierarchy` | `string[]` | Nein (kann leer sein) | Ortshierarchie von außen nach innen (`[System, Planet, Mond, Ort]`) |
| `location_display` | `string \| null` | Ja | Formatierter Orts-String (`"Stanton • Crusader • Yela"`) |
| `jurisdiction` | `string \| null` | Ja | Aktuelle Rechtszone |
| `armistice_zone` | `boolean` | Nein | `true`, falls der Spieler sich in einer Waffenruhe-Zone befindet |
| `locomotion` | `string` | Nein | Einer von: `"on_foot"`, `"eva"`, `"seated"`, `"unknown"` |
| `vehicle` | `string \| null` | Ja | Aktuelles bzw. letztes bekanntes Schiff / Fahrzeug |
| `crime_stat` | `number \| null` | Ja | Aktueller CrimeStat (`0`–`5`) – `null`, wenn deaktiviert |
| `environment` | `object \| null` | Ja | Umgebungsdaten (`breathable_atmosphere`, `external_temperature_c`, `ambient_radiation`, `low_oxygen`) |
| `contract` | `object \| null` | Ja | Aktive Mission (`title`, `giver_name`, `current_objective`, `objectives_completed`, `objectives_total`) |
| `threat_tags` | `string[]` | Nein (kann leer sein) | Vom Spieler gewählte Tags: `"safe"`, `"npc_hostiles"`, `"pvp_hostiles"`, `"no_oxygen"` |
| `note` | `string \| null` | Ja | Optionaler Freitext-Hinweis des Spielers |

---

## 3. Event: `downed_resolved`

Wird automatisch gesendet, wenn die Option **„Notruf bei Tod/Heilung aufheben“** aktiv ist und der Spieler nach dem Absenden stirbt (`Incapacitated -> Dead`) oder wiederbelebt wird (`Incapacitated -> Alive`).

### Beispiel-Payload

```json
{
  "schema_version": 1,
  "event": "downed_resolved",
  "alert_id": "sos_19b34a2c8f1_1",
  "timestamp_utc": "2026-12-19T04:18:05.120Z",
  "resolution": "dead",
  "action": "delete_with_notice",
  "player_name": "CmdrNova",
  "location_display": "Stanton • Crusader • Yela • Jumptown"
}
```

### Feld-Referenz (`downed_resolved`)

| Feld | Typ | Beschreibung |
| :--- | :--- | :--- |
| `schema_version` | `number` | Immer `1` |
| `event` | `string` | Immer `"downed_resolved"` |
| `alert_id` | `string` | Identische `alert_id` wie im zugehörigen `downed_alert` |
| `timestamp_utc` | `string` | ISO-8601 / RFC-3339 Zeitstempel (UTC) |
| `resolution` | `string` | `"dead"` (Spieler gestorben / Respawn) oder `"revived"` (Spieler wiederbelebt / geheilt) |
| `action` | `string` | Empfohlene Aktion für Bots/Dashboards: `"delete_with_notice"` |
| `player_name` | `string \| null` | Ingame-Handle des Spielers |
| `location_display` | `string \| null` | Letzte bekannte Position |

---

## 4. Verhalten bei Discord Webhooks

- Beim Senden eines Notrufs hängt die App `?wait=true` an die Webhook-URL an, um die erzeugte Discord `message_id` zu erhalten.
- Das gesendete Embed nutzt die Farbe `#E74C3C` (Warn-Rot) und listet alle aktivierten Telemetrie-Felder inkl. aktiver Mission, CrimeStat, Umgebung, Gefahren-Tags und Notiz auf.
- Wechselt der Spieler anschließend von `Downed -> Dead` oder `Downed -> Revived`, sendet die App automatisch ein `PATCH /messages/{message_id}`, entfernt das rote Notruf-Embed (`embeds: []`) und ersetzt es an Ort und Stelle durch einen kompakten Hinweis (ohne erneuten Channel-Ping).
