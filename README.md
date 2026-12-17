# BrightIdea – viðbót fyrir ReelNotes

Stjórnun á BrightSign skjám: skjáir og kynningar, efnissafn og tímaáætlun í BrightSign
aðganginum (BSN.cloud), sem **viðbót (plugin) í ReelNotes**. Byggt á BrightIdea 1.0.4.

## Í ReelNotes

- **BrightIdea-flipi** við hlið Rýna og Klippa (og í valmyndinni *Viðbætur*): opnar BrightIdea
  í eigin glugga eða færir gluggann fram.
- **Hægrismellt á myndir, myndbönd eða hljóð í safni ReelNotes › Senda í BrightSign
  efnissafn**: skrárnar hlaðast upp í opnu möppuna í Efni (margar í einu ef margar eru valdar).
- Safnið í BrightIdea opnast í sömu möppu og safn ReelNotes. Hægrismellt á skrá þar:
  **Opna í ReelNotes** og **Sýna í safni ReelNotes**.
- Nýjar útgáfur setur ReelNotes upp (*Viðbætur*); BrightIdea leitar ekki sjálft að uppfærslum
  þegar það er opnað úr ReelNotes. Opnað eitt og sér virkar það eins og áður.

Samskiptin við ReelNotes eru lýst í `docs/PLUGINS.md` í ReelNotes (ein JSON-lína í einu á
stdin/stdout). Kóðinn hér er í `src/host.rs`.

## Smíða viðbótina

Windows:

```
powershell -File packaging\make-plugin.ps1
```

Mac:

```
sh packaging/make-plugin.sh
```

Útkoman er `dist/brightidea-<útgáfa>-windows.rnplugin` (eða `-mac.rnplugin`).

## Útgáfur

1. Hækkaðu `version` í `Cargo.toml` (t.d. 1.1.1) og vistaðu.
2. Settu merki (tag) `v1.1.1` á vistunina og sendu það á GitHub.
3. GitHub smíðar viðbótina fyrir Windows og Mac og hengir `.rnplugin`-skrárnar við útgáfu hér.
4. Í ReelNotes: *Viðbætur › Stjórna viðbótum › Bjóða öllum…* og veldu skrána. Þá býðst öllum
   á vinnustaðnum að setja hana upp eða uppfæra (hún fer í `_ReelNotes/plugins/` í
   sameiginlegu möppunni).

## Réttindi

Allur réttur áskilinn. Þetta er ekki opinn hugbúnaður; kóðann má hvorki afrita, dreifa né
nota án leyfis eiganda.
