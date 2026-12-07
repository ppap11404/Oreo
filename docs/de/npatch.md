---
layout: default
title: "NPatch-Kompatibilität"
lang: de
---

# NPatch-Kompatibilität

*Maschinelle Erstübersetzung; Termini, Code und Pfade bleiben unverändert, im Zweifel gilt das englische Original.*

Jede neue Partie aktiviert die implementierten NPatch-Funktionen einschließlich der NPExt-Korrekturen. Frühere Starteinträge `[VERA] NPatch=` und Regeleinträge `[General] NPatch=` werden für neue Partien ignoriert. Beim Laden gelten die Regeln des Spielstands.

## Funktionen

Die Funktionspfade stehen in [NPatch-Funktionen und NPExt-Korrekturen](npatch-features.md);
dieselbe Seite indexiert die NPExt-Fehlerbehebungs-Ketten nach Verhalten.

- `VehicleParachute=` wählt die Kabinenhaube für aus der Luft abgeworfene Nicht-Infanterie.
- `AIPlanningCount=`, `AIBuildLimit=`, `EnableAIBuildLimitation=` und
  `DisableParallelAIQueues=` decken KI-Planung, Produktionslimits und -warteschlangen ab.
- `[Sides]`, `SideGateOne/Two`, `OverlayWalls` und `PlayableCountries` decken zusätzliche Seiten ohne Ares ab.
- Die NPExt-Korrektur-Ketten sind nach Verhalten indexiert, von Rules-Lesevorgängen bis zur Szenariolebensdauer.

## Originalprojekt und Autoren

VERA20K implementiert das dokumentierte Verhalten in Rust. Es lädt `gamemd.exe` weder noch patcht es sie, und es verteilt keine NPatch-Binärdateien weiter.

NPatch (NewPatch) ist eine RockPatch-basierte YR-Plattform, die von **CnCVK (VK)**, einem ehemaligen RockPatch-Entwickler, erstellt wurde. Das Projekt hat mehrere Ausgaben:

- **NPatch 1.00** – die Originalversion, veröffentlicht von CnCVK.
- **NPatch Extended (NPExt)** – im Januar 2011 von **LH_Mouse** als Erweiterung von NPatch SE/AE veröffentlicht; das Handbuch ist NPExt #169 (2011) und dankt pd und CnCVK. Es ist neuer als das ursprüngliche NPatch, aber älter als NPSE 2.0. VERAs Legacy-Pfad `EnableAIBuildLimitation` zitiert den NPExt-Leser `ext173` (`0xC2D132`, Gate `0xC2CF67`).
- **NPatch Special Edition (NPSE)** – Installer #0020 auf CnCVKs NPatch-Downloadseite. Das Handbuch und das Änderungsprotokoll von **NPSE 2.0 #359** stammen von **lydjjlyd**; der letzte Eintrag ist auf den 2026-07-07 datiert.
- **NPatch Autumn Edition (NPAE)** – Installationsprogramm Nr. 0011 auf derselben Seite.

Das NPSE-2.0-Handbuch nennt seine Tester **我爱二次元**, **蓝天白云fd**, **好人先昇**, **行少** und **凌敏SHOS**. Dieses Handbuch und seine Veröffentlichung sind die Quelle für die oben genannten `0xC3xxxx`-Adressen.

简体中文：[Erweiterungsunterstützung und ursprüngliche Autoren](../zh-CN/credits.md)。

<a id="cross-extension-compatibility"></a>
## Kompatibilität zwischen Erweiterungen

Ares, Phobos und NPatch sind kombinierbar. Neue Partien aktivieren die implementierten Erweiterungen.

Jede implementierte Funktion muss weiterhin arbeiten, wenn Ares läuft oder die anderen Fähigkeiten einkompiliert sind. Eine Kette darf vom **eigenen** Zustand einer anderen Fähigkeit abhängen (zum Beispiel einem Phobos-Schlüssel, den nur ein Phobos-Typ liest), aber sie darf nicht annehmen, dass die anderen Funktionen fehlen, und sie darf keinen Zustand erneut besitzen, den eine andere Fähigkeit bereits besitzt. Wenn zwei Erweiterungen dieselbe native Stelle berühren, gewinnt eine von ihnen durch nativen Vorrang, und die andere behält ihren eigenen Eigentümer — die Phobos-Strahlungsaktivierung, die die Retail-Aktivierung ersetzt, wobei die Retail-Substitution für Builds ohne die Fähigkeit erhalten bleibt, ist das Muster, dem zu folgen ist.

Die Build-Fähigkeit wird pro Kombination aufgezeichnet: Ein Spielstand aus einer Kombination lässt sich nicht in einer anderen laden, sodass ein gemischter Build nie einen Spielstand liest, der von einem Build mit einer einzelnen Erweiterung geschrieben wurde. NPatch verließ diese Matrix, als es ein Schalter pro Spiel wurde: Jeder Build trägt es, und ein Spiel mit NPatch-Schlüsseln unterscheidet sich von einem Stock-Spiel durch seinen Rules-Digest, nicht durch den Build-Stempel. Ein Spielstand, der von einem Build mit noch vorhandener `npatch`-Funktion geschrieben wurde, nennt diese Fähigkeit und wird vom aktuellen Build abgelehnt, der die Abweichung benennt.
