# BrightIdea – flipi í ReelNotes

Stjórnun á BrightSign skjám (BSN.cloud) sem **flipi inni í ReelNotes**, við hlið Rýna og
Klippa, með safn ReelNotes vinstra megin. Byggt á BrightIdea 1.0.4.

## Í ReelNotes

- **BrightIdea-flipinn**: skjáir, skjáhópar og kynningar. Smelltu á skjá til að sjá og stýra
  honum; dragðu kynningu á skjáhóp eða skjá til að spila hana þar; opnaðu kynningu til að
  breyta henni á tímalínu (og dagskrá dagsins neðst).
- **Safnið er safn ReelNotes**: dragðu myndir eða myndbönd úr því á tímalínu kynningar eða í
  efnissafnið hennar til að hlaða þeim upp. Hægrismellt á skrár í safninu › **Senda í
  BrightSign efnissafn** hleður þeim upp í opnu möppuna í efnissafninu.
- Flipana Efni og Tímaáætlun er ekki lengur að finna (efnissafnið er í kynningunum og
  dagskráin í dagskrá dagsins).
- Nýjar útgáfur setur ReelNotes upp (*Viðbætur*).

## Hvernig þetta er smíðað

BrightIdea er safn (`brightidea.dll` / `libbrightidea.dylib`) sem ReelNotes hleður inn, og lítið
hjálparforrit (`brightidea-helper`) fyrir innskráningu og forskoðun (vefgluggar). Safnið teiknar
með sama viðmótssafni og ReelNotes og þarf því að vera smíðað með **sama þýðanda og sömu
útgáfu af `plugin-api`** og ReelNotes-útgáfan sem það er fyrir; annars neitar ReelNotes að nota
það (og segir frá því). Þess vegna:

- þessi mappa þarf að vera inni í kóða ReelNotes, í `private-plugins/brightidea` (hún er
  undanskilin í `.gitignore` ReelNotes), og
- `reelnotes-version.txt` segir fyrir hvaða útgáfu ReelNotes hún er smíðuð (GitHub sækir þá
  útgáfu ReelNotes og smíðar inni í henni).

Samskiptin eru lýst í `docs/PLUGINS.md` í ReelNotes. Kóðinn sem tengir BrightIdea við ReelNotes
er í `src/tab.rs` og `src/lib.rs`.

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

1. Hækkaðu `version` í `Cargo.toml` (t.d. 2.0.1). Ef ný útgáfa af ReelNotes breytir
   `plugin-api` eða þýðandanum: settu útgáfu hennar í `reelnotes-version.txt`.
2. Settu merki (tag) `v2.0.1` á vistunina og sendu það á GitHub.
3. GitHub smíðar viðbótina fyrir Windows og Mac og hengir `.rnplugin`-skrárnar við útgáfu hér.
4. Í ReelNotes: *Viðbætur › Stjórna viðbótum › Bjóða öllum…* og veldu skrána. Þá býðst öllum
   á vinnustaðnum að setja hana upp eða uppfæra.

## Myndir fyrir vefsíðu

`screenshots/make-samples.ps1` býr til tilbúin sýnishorn. Í sýnishornaham (skráin
`synidaemi.txt` í gagnamöppu viðbótarinnar í prófíl ReelNotes) sýnir BrightIdea aðeins
tilbúna skjái og kynningar: engan aðgang, ekkert net.

## Réttindi

Allur réttur áskilinn. Þetta er ekki opinn hugbúnaður; kóðann má hvorki afrita, dreifa né
nota án leyfis eiganda.
