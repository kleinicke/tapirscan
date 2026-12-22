# Release notes

## Unreleased

- **Removed: the experimental Turbo presets** (`experimentalTurbo: 2 | 4 | 8 | 16`
  in JavaScript, `wasm/experimental-turbo*.wasm`, the `abi_turbo` error code and
  the WASM export `tapirscan_experimental_turbo`). Use `mode: "low"`. The npm
  package is 11 MB smaller unpacked; `inspect` results always have a `mode`.
- **High and Very High are one mode.** Both names are accepted everywhere and mean
  High; results report `high`. High now reads everything Medium reads, then scans two
  altered copies of the image (turned and resized, and enlarged) and adds what they
  read: 573 instead of 541 codes on 480 test photos, in 278 instead of 323 ms per
  photo. JavaScript no longer ships `high.wasm` and `very-high.wasm`; High loads
  `medium.wasm`.
- Medium and High read more blurred and low-resolution retail codes, faster: EAN-13,
  UPC-A, EAN-8 and UPC-E in unread boxes are now read from their gray levels, by
  comparing the row with a drawn, blurred symbol. This replaces nine slower retries.
  With the retail formats, Medium reads 4,497 instead of 4,253 codes on 6,175 test
  photos, in 18 instead of 30 ms per photo, and its time varies less between nearly
  equal images, such as frames turned by a fraction of a degree.
- The writer API (`tapirscan/write`, `tapirscan.write`) is no longer a preview.
- Medium reads Data Matrix codes in large photos (long side over 3,072 pixels)
  faster, about 8–10 % less scan time on 12-megapixel photos with the common
  formats: the first whole-image Data Matrix pass runs on a half-size copy and
  returns to full size only where a located code stays unread.
- DataBar and DataBar Expanded scans check the guard bars and character widths
  before the finder patterns: 6–8 % faster in photos when DataBar is selected
  alone, same reads.
- Medium no longer repeats the denser DataBar sweep or the second Micro QR scan
  on unread frames larger than full HD: with every format selected, 15–25 %
  less scan time on large photos without a read (6 % on 2D label photos), same
  reads.
- Medium, High and Very High read more DataBar Limited codes in large photos:
  the whole-image sweep now covers DataBar Limited, whose short symbols vanish
  on the reduced raster that locates the other linear formats. 6 more of 231
  generated DataBar Limited codes in Medium, about 1 % more scan time with every
  format selected.
- All modes read wide rMQR codes (77 to 139 modules) that are turned by a few
  degrees: candidate grids are now judged on the timing pattern next to the
  finder, before refinement fits the far end. 146 instead of 78 of 154
  generated wide rMQR codes, and 36 instead of 23 of 60 rMQR codes in
  12-megapixel photos, at the same speed.
- Wide rMQR codes seen at an angle, and those under uneven light, read more
  often: when the affine grid does not decode, rMQR fits a perspective grid to
  the finder, timing, corner pattern and both format copies, and samples it in
  gray with a threshold that follows the timing modules along the symbol.
  40 instead of 36 of 60 rMQR codes in 12-megapixel photos, same speed.
- PDF417 codes with large, blurred modules are found in photos: the start and
  stop patterns are also accepted when blur thins their narrow bars, not only
  when ink spread widens them. Such a code used to be found or missed depending
  on a few pixels of framing; 6 more PDF417 reads across the 2D and all-format
  test sets, same speed.
- More flat or small PDF417 codes are found in large photos: a guard pattern
  seen on only two sampled rows gets extra rows until it can be fitted, and the
  search for a symbol's top and bottom stops at a dark background instead of
  running on along it. 12 more PDF417 reads in the 2D and large-photo test
  sets; frames without PDF417 cost no extra time.
- Small, dense Data Matrix codes in large photos with textured backgrounds
  are found: thin texture lines no longer take the candidate slots ahead of
  the symbol. 5 more Data Matrix reads in 12-megapixel photos, same speed.
- Linear codes on curved labels (jars, cans, bottles) are found more often:
  when the label shears the bars, the fragments of one symbol are joined into
  one box again instead of being tried as separate partial symbols. 18 more
  EAN/UPC reads in the retail and rotation test sets, no new wrong values, same
  speed.
- Frames without a Data Matrix code spend less time looking for one: a
  candidate's finder pattern is rejected after checking two of its sides when
  neither can belong to the L. About 1 % faster on photos without codes, same
  reads.
- ITF codes on curved labels and labels seen at an angle read more often: the
  quiet zone after the stop pattern is measured in that end's own module width,
  and the narrow/wide check follows the smooth change of scale along the
  symbol. 30 instead of 19 of 34 generated ITF-14 codes on bottles and curved
  labels, 3 more ITF reads in the all-format and mixed-linear sets, no new
  wrong values in 10,500 retail photos, same speed.
- POSTNET and PLANET codes seen at a slight angle read more often: the bar ends
  that should line up may now drift by a quarter of the tall/short height step
  along the row, as perspective makes them do. 117 instead of 92 of 173
  generated POSTNET codes and 62 instead of 60 of 110 PLANET codes, no reads in
  18,000 photos and generated frames without postal codes, same speed.
- Blurred postal codes read more often: when nothing reads but bar rows were
  found, a last threshold pass with a wider window keeps the gaps between
  blurred bars open at their ends. 123 instead of 117 of 173 generated POSTNET
  codes, 65 instead of 62 of 110 PLANET codes and one more RM4SCC code; no new
  reads in 18,000 frames without postal codes, which a postal-only scan reads
  about 7 % slower.
- Blurred Code 128, Code 93 and ITF read more often: frames without a linear
  read try a much stronger contrast restoration in their two strongest boxes.
  8 more of 300 generated codes and 3 more in 5,315 all-format photos; no new
  values in 18,000 photos, under 1 ms more on frames without a read.
- MSI Plessey labels with narrow quiet zones read: 3 instead of 8 modules on each
  side are enough. 43 instead of 39 of 80 generated codes; no new values in
  18,000 photos scanned for all unchecked formats.
- ITF labels with narrow quiet zones read: 4 instead of 7 modules on each side are
  enough. 48 instead of 46 of 60 generated codes and one more in 5,315 photos; no
  new values in 18,000 photos.
- Codabar labels with narrow quiet zones read: 3.5 instead of 5 modules on each
  side are enough. 44 instead of 37 of 60 generated codes; no new values in
  18,000 photos.
- Code 39 labels with narrow quiet zones read: 3.5 instead of 5 modules on each
  side are enough. 9 more values in 5,315 all-format photos; no new values in
  18,000 photos without Code 39.
- Tilted MaxiCode symbols read: when the message around the finder reads but the
  rest does not, the reader tries perspective-corrected grids. Generated symbols
  tilted by 25 to 55 degrees now read, and 5 more of the all-format photos; frames
  with unreadable MaxiCode symbols take a few milliseconds longer.
- Medium reads Code 39 from the strong contrast restoration that frames without
  any linear read already try, so heavily blurred Code 39 symbols (narrow elements
  defocused past about 0.6 module) decode; other checkless formats stay limited to
  original profiles.
- Medium no longer discards Code 39 reads from restored scan lines of symbols with
  narrow bars under two pixels wide: small blurred Code 39 symbols now read, 10
  more of the all-format photos, with no new wrong values in about 20,000
  development frames.
- KIX symbols on labels with narrow margins read: the label edge beyond the last
  bar no longer counts as a further bar (which made the reader treat the row as a
  part of a longer one). Symbols cut off by the image border are still not read.
  Generated bench set KIX 32 -> 37/60, no change on about 18,000 development
  frames.
- Postal codes with modules of one to two pixels read more often: where bar rows
  were found but none decoded, the area around them is read again at twice the
  size (at most two fifths of the image). Generated bench set RM4SCC +1, KIX +2,
  Intelligent Mail +4, POSTNET +1 of 60 each, no change on about 20,000
  development frames.
- Blurred MSI Plessey symbols read: the contrast-restored retries of Code 128,
  Code 39, Code 93 and ITF now include MSI. Generated bench set MSI 43 -> 50/80
  (18 of the 80 carry no check digit and stay unread by design), no change on
  about 20,000 development frames.
- MaxiCode: the finder now fits the bullseye as an ellipse along 32 rays, so
  symbols tilted in two directions (an ellipse leaning off the image axes) are
  sampled on the right grid; the previous axis-aligned shape is tried after it.
  Synthetic camera MaxiCode 41 -> 62 of 120, stress sheets 493 -> 642 of 700, no
  new false reads.
- Data Matrix: a candidate the plane grid cannot read is sampled once more on a
  grid bent to its measured outline (the edges of the L and of the clock tracks,
  and the module boundaries along the clock tracks), so codes on curved labels and
  gently warped paper read more often. Synthetic curved 2D set Data Matrix 24 ->
  29 of 118; 6 more labelled Data Matrix reads on the development sets, no lost
  reads, time unchanged.
- Micro QR: an orientation of a finder under three pixels a module that does not
  decode from the threshold image is tuned in gray to the separation of its
  finder, separator and timing modules, then sampled against the level they give.
  Synthetic format sheets Micro QR 29 -> 34 of 60, curved labels 26 -> 29 of 42; 4
  more labelled reads in large frames, no lost or new false reads, time within 1%.
- PDF417: a frame whose rows or guards localize a symbol that no row reads is read
  again after sharpening, which separates the narrow runs that defocus and motion
  blur merge. Synthetic format sheets PDF417 37 -> 43 of 60 (with curved labels 63
  -> 70 of 108); 4 more labelled reads (plus 3 of a binary payload) on the
  development sets, no lost or false reads, time within 0.3%.
- Code 128, Code 39, ITF, Code 93 and MSI: frames that the strong contrast retry
  still leaves without a linear read try its two boxes once more on rows averaged
  along the bars, which keeps heavily blurred narrow elements above the pixel
  noise. These reads need three agreeing rows, and ITF from them eight digits. 20
  more labelled reads on the development sets (Code 39 +10, ITF +5, Code 128 +5),
  none lost, no false reads, time within 1%.
- MSI Plessey is read without a check digit: every digit is returned (a mod-10
  check digit, if printed, as before) and none is verified. Quiet zones, one
  narrow/wide model for all bars and three agreeing rows still guard it. Synthetic
  MSI sheets: 52 -> 64 of 80 and 241 -> 325 of 400 (stress set, 30% without check
  digit), no wrong values; no MSI reads on 20,000 development frames with MSI
  requested.
- Codabar joins the contrast-restored linear retries of Code 128, Code 39, ITF,
  Code 93 and MSI. Synthetic format sheets Codabar 44 -> 48 of 60, no wrong
  values; development sets unchanged, time +0.4%.
- POSTNET and PLANET symbols whose bars merge, a module of about a pixel or
  blurred, are read from the gray levels of the joined bars. On generated camera
  images POSTNET reads went from 43 to 55 of 60; scans with postal formats
  requested take about 2% longer.
- RM4SCC, KIX, Intelligent Mail and the other four-state postal codes are also
  read from the gray levels of merged bars, a module of about a pixel or blurred.
  On generated camera images RM4SCC reads went from 38 to 47 of 60, KIX from 39 to
  49 and Intelligent Mail from 40 to 44; scans with postal formats requested take
  up to 2% longer.
- Code 128, GS1-128 and Code 93 symbols whose bars and spaces are about a pixel
  wide are read from the gray levels of their strongest boxes when the threshold
  readers find nothing (Medium effort and up). Generated camera images with
  modules of 0.85 to 1.5 pixels went from 70 to 99 of 120 Code 128 reads and from
  20 to 38 of 60 Code 93 reads, the synthetic format sheets from 103 to 110 of 120
  Code 128 and from 49 to 53 of 60 Code 93 reads, and the full-frame format set
  gained 131 labeled values with none lost or misread. Scans of the default
  formats take about 1% longer, scans of Code 93 alone up to 0.9 ms longer per
  frame without a symbol.
- Code 39 symbols whose bars and spaces are about a pixel wide (wide elements
  twice the narrow ones) are read the same way. Without a check character such a
  read needs a closer fit, three light modules beyond both ends, and the same
  pattern in the upper and lower rows of the box. Generated camera images with
  modules of 0.85 to 1.5 pixels went from 26 to 43 of 60 reads, the synthetic
  format sheets from 43 to 55 of 60, and the full-frame format set gained 4
  labeled values with none lost or misread. Generated Code 93 symbols, whose ends
  are now also found at a lower darkness, went from 38 to 45 of 60 (sheets 53 to
  52). Scans of the default formats take up to 1% longer.
- ITF symbols whose bars and spaces are about a pixel wide (wide elements three
  times the narrow ones) are read from gray levels too, under the same rules as
  Code 39, with at least three digit pairs. Generated camera images with modules
  of 0.85 to 1.5 pixels went from 22 to 43 of 60 reads and the synthetic format
  sheets from 48 to 55 of 60; the full-frame format set gained 8 labeled values
  with the default formats and 10 with ITF alone, with none lost or misread.
  Lengths whose start and stop patterns fit poorly are no longer refined, which
  makes scans of Code 93 or Code 39 alone up to 14% faster; scans of the default
  formats take up to 2% longer, of ITF alone up to 0.5 ms per frame.
- Codabar symbols whose bars and spaces are about a pixel wide are read from gray
  levels too, under the same rules as Code 39. Their characters take ten or eleven
  modules, so the widths that fill the symbol best are searched with the length
  and perspective. Generated camera images with modules of 0.85 to 1.5 pixels went
  from 22 to 35 of 60 reads and the synthetic format sheets from 48 to 54 of 60,
  with nothing lost or misread on the other sets and no new reads on 6135 images
  without Codabar. Scans of the default formats take no longer; scans of Codabar
  alone take up to 1 ms per frame longer.
- Gray-level linear reads no longer stop at a stop-like pattern inside the symbol:
  a read whose ends take in the best one's, with more characters, wins. On
  generated ITF sheets a truncated 12-digit read of a 14-digit symbol became the
  right value (43 to 44 of 60); default formats and ITF, Code 39 or Codabar alone
  read the same elsewhere and are no slower, with no new reads on about 6,100
  images without them.
- Pharmacode symbols of twelve bars or more read with quiet zones of three and a
  half space widths (seven modules) instead of five, unless a bar follows closely,
  as where blur takes out bars inside a symbol. Generated sheets: 29 to 36 of 60
  read with the expected value, no wrong values; no new reads on about 6,500
  images and real photos without Pharmacode; default formats unchanged.
- MSI Plessey symbols with modules about a pixel wide are read from gray levels,
  like Code 39, ITF and Codabar, with the stop matched together with two light
  modules beyond it. Generated MSI sheets: 325 to 339 of 400 and 64 to 69 of 80,
  no wrong values; no new reads on about 6,500 images without MSI; default formats
  unchanged, MSI alone up to 0.3 ms per frame slower.
- The gray Code 93 reader matches the stop, which ends in a one-module bar, with
  two light modules beyond it: one more of 50 generated one-pixel symbols is read,
  with no new values on about 6,100 images without Code 93 and no change in time.
- MSI Plessey reads with the documented three light modules before the start: the
  general start test asked for twice the first bar, four modules for MSI's wide
  start bar, and missed labels trimmed close to the symbol. Generated MSI sheets:
  339 to 348 of 400 and 69 to 70 of 80, no wrong values; no new reads on about
  6,500 images without MSI; default formats unchanged, MSI alone 0.2 ms per frame
  slower.
- IATA, Matrix and Datalogic 2 of 5 read labels trimmed close to the symbol on a
  dark ground: three light modules suffice where a dark run of seven lies right
  beyond. Generated IATA sheet: 36 to 38 of 60, no wrong values; no new reads on
  about 6,500 images without them or on photos; time unchanged.
- The gray reader of one-pixel Code 128, Code 93, Code 39, ITF, Codabar and MSI
  also tries each box lengthened over the edges that continue beyond it, since
  such symbols are often located only in part. Generated one-pixel sheets: Code
  128 47 to 51 of 60, Code 93 47 to 51, Code 39 43 to 44, ITF 44 to 45, bench
  sheets +2, no wrong values; 22 more labelled values on the all-format set at
  default formats; no new reads on about 6,000 to 6,500 images without each
  symbology; about 1% slower at default formats.
- One-pixel Codabar read from gray levels needs two and a half light modules
  beyond each end instead of three, for labels trimmed close to the symbol:
  generated one-pixel sheet 35 to 37 of 60, no wrong values, no new reads on about
  6,100 images without Codabar, time unchanged.
- ITF reads labels trimmed close on a dark ground: two and a half light modules on
  each side are a quiet zone where a dark run wider than any ITF bar lies beyond
  both. Generated sheets: one-pixel ITF 45 to 47 of 60, bench 55 to 57, no wrong
  values; no new reads on about 6,100 images without ITF or on the photo sets at
  default, ITF-only or all linear formats; time unchanged.
- The last linear readers of a frame without a read (strong contrast, averaged
  rows and gray levels) try the strongest boxes at least nine tenths inside the
  image, so the long stripes of a textured ground such as corrugated board no
  longer take the place of a small label. Generated one-pixel sheets: Codabar 37
  to 39 of 60, Code 128 51 to 53, Code 93 51 to 52, ITF 47 to 49, MSI stress 349
  to 350, no wrong values; one more labelled read and one false ITF read fewer on
  the photo sets; time unchanged.
- Code 39 symbols whose wide elements are three times the narrow ones and ITF
  symbols whose wide elements are twice the narrow ones, both common outside the
  ratios the gray-level reader was built for, are now read at Medium and up when
  their bars are about a pixel wide. The other ratio is tried only where the first
  one's start and stop patterns fit. Rendered test symbols of 0.9 and 1.05 pixel
  modules: Code 39 at 3:1 8 to 31 and 19 to 32 of 40, ITF at 2:1 1 to 25 and 21 to
  35 of 40; 34 more labelled reads on the all-format photos, none lost, no new
  false values, time unchanged.
- Blurred Codabar, ITF and Code 39 symbols of one-pixel modules in a box with some
  background around them read more often at Medium and up. The background sets
  the light level, so the ends found under heavy blur lie outside the outer bars,
  and the length search placed the start and stop patterns there and picked the
  wrong module count; it now also tries them a little inside the outermost ends.
  Rendered test symbols of 0.9, 1.05 and 1.3 pixel modules, of 40: Codabar 14 to
  34, 25 to 39 and 33 to 40, ITF at 2:1 25 to 29 and 35 to 40, Code 39 34 to 35;
  three more labelled reads on the all-format photos, none lost, no new false
  values, time up 0.6 % (1 % with only the formats without a check character).
- Blurred Code 39 symbols whose wide elements are three times the narrow ones, and
  ITF symbols with two times, no longer read with a wrong or missing character at
  Medium and up. The patterns of the usual ratio could pass on them and were kept
  without trying the other ratio; now the reads of both ratios compete unless the
  first fits very closely. Of 2,000 rendered blurred symbols of one-pixel modules
  each: Code 39 at 3:1 from 44 to 4 wrong values (40 more right), ITF at 2:1 from
  21 to 2 (19 more right); same reads on the photo sets, about 4 % more time when
  Code 39 is scanned alone and 1–3 % for ITF alone.
- Micro QR symbols blurred by about half a module, at any module size, are read.
  Blur thins the finder's ring, so a finder whose thresholded outline comes out
  smaller than its runs say is read in gray: the blur that best explains the
  finder's levels is taken off the other modules before the format and data are
  read. Synthetic camera frames with defocus of 0.4 modules and more 5 -> 19 of
  57, milder ones 226 -> 233 of 243, format sheets 34 -> 38 of 60; 11 more
  labelled reads on the development sets, no lost or new false reads; about 3 %
  more time when Micro QR is scanned alone, within 0.3 % with all formats.
- Short MSI Plessey and ITF symbols are read: MSI Plessey of one to three digits
  and ITF of a single digit pair, with quiet zones of seven modules on both sides
  (ten for one MSI digit). A one-pair ITF read must also show one wide-narrow
  difference for its bars and spaces and the same narrow width in its start, pair
  and stop, which keeps out runs of a blurred Pharmacode or of an EAN-13
  foreshortened on a curved label. On a new synthetic set of short symbols, MSI of
  one to three digits 0 -> 31 of 40 and two-digit ITF 0 -> 16 of 21; no lost or new
  false reads on the development sets or on 7,835 frames scanned for MSI, ITF,
  Codabar and Code 39; time unchanged.
- Code 128, Code 93, Code 39, ITF, Codabar and MSI Plessey symbols under glare,
  shading or heavy blur are read more often at Medium and up. When a box's own
  light and dark levels give no gray read and vary along it, its rows are read
  against levels taken in blocks of five wide modules; a box gives a second read
  from the mean of every three samples for modules wider than about two and a half
  pixels (blur or motion over several pixels), if its middle level is crossed
  often enough for a symbol and not too often; a box whose edges continue as far as
  was looked is lengthened once more; Code 93 symbols of up to 80 symbol
  characters and Code 128 control characters are read. ITF reads of only three
  digit pairs need lighter quiet zones, as such a read also fits inside a blurred
  EAN or UPC symbol. 79 more labelled reads on the development sets (Code 128 24,
  Code 39 22, ITF 19, MSI Plessey 14), among them synthetic camera frames of linear
  symbols 464 -> 494 of 1,240, small linear symbols 207 -> 217 of 360 and MSI
  Plessey stress frames 361 -> 372 of 400; none lost, no new false values; about
  2–3 % more time.
- Small four-state postal symbols whose trackers come out one pixel wide and two
  tall are read: such bars were dropped as specks. Six more RM4SCC, KIX and
  Intelligent Mail reads on the synthetic format sheets (774 -> 780 of 920, each
  scanned for its own format); no new reads on 21,856 development frames scanned
  for every postal format; about 1–3 % more time when postal formats are scanned.
- Inverted (light on dark) Code 39, ITF, Codabar and MSI Plessey symbols are read
  from Medium up in images with nothing else to read, as Code 128, Code 93 and the
  retail codes already were; they are probed after those, as they carry no
  mandatory check character. EAN-13 scanned alone also gets the retail probe, which
  its scan skipped. Inverted copies of the all-formats frames 1,116 -> 1,302 of
  7,620 symbols and of the synthetic camera frames of linear symbols 181 -> 326 of
  1,240 (both scanned for the default formats); EAN-13 alone on inverted frames
  0 -> 113 of the same camera set. On the development sets 4 more reads (inverted
  symbols on the atlas sheets) and none lost; up to about 1 % more time on frames
  without inverted symbols, and 1–2 % for EAN-13 alone.
- Blurred, tilted and large MaxiCode symbols are read more often. Where the
  thresholded rings place the finder off by a fraction of a module, the module grid
  is refined on gray samples (shift, scale, shear and perspective, near the
  bullseye first) until the samples hit module centers; symbols of six pixels per
  module or more are refined on a copy of their region averaged down first. Ring
  widths under blur and tilted bullseyes are also tolerated more. Synthetic camera
  frames of single symbols 62 -> 80 of 120; on the development sets 295 more
  labelled reads (most of them MaxiCode on the atlas sheets and the all-formats
  frames) and none lost, at about the same time.
- MaxiCode symbols of under about two pixels per module are read from Medium up:
  the two likeliest small bullseyes that fail the ring checks, each backed by
  several candidate centers, are read again on a copy of their surroundings
  enlarged twice. Written symbols of 1.6–1.9 pixels per module 11 -> 22 of 24, UPS
  label photos reduced to 500 pixels 9 -> 29; on the development sets 8 more
  labelled reads (large frames and all-formats frames) and none lost; up to about
  1 % more time when MaxiCode is scanned.
- Code 39 and Codabar symbols on labels trimmed close to the symbol on a dark
  ground are read with two and a half modules of quiet zone, as ITF already was,
  when a dark run wider than any of their bars lies right beyond both ends. Code 39
  read from gray levels may also fit more loosely where every character clearly
  leads every other pattern. Synthetic display frames (symbols over a share of the
  frame width, some on tight labels) Code 39 58 -> 63 and Codabar 52 -> 55 of 80;
  on the development sets 7 more labelled Code 39 reads (all-formats frames) and
  none lost, at the same time.
- Symbols on stripes or similar texture keep a box of their own from Medium up: a
  box within the length of one at least twice as tall, with enough bar segments
  of its own, no longer merges into it, while lower parts that lengthen a box (an
  occluded stretch of a symbol) and specks inside it still join. The same display
  frames 518 -> 528 of 640 over eight linear formats (EAN-13 and UPC-A 5, MSI
  Plessey 2, Code 93, Codabar and ITF 1 each); on the development sets 2 more
  labelled reads (EAN-13 on the real mixed frames, Code 39 on the synthetic format
  sheets) and none lost, at about the same time.
- Postal symbols in large frames full of texture are read more often: where the
  bar-row search stops at its work limit in the upper half of a frame of at least
  1200 pixels on each side and nothing reads, it runs once more on a half-size
  copy, which has fewer specks. Synthetic display frames of POSTNET, RM4SCC, KIX
  and Intelligent Mail 285 -> 288 of 320; no new reads on the development sets
  scanned for every postal format, at 1–3 % more time there.
- Small symbols in large frames are read more often in Medium: where a symbol
  read in a frame of more than 1024 pixels is shorter than 80 pixels on the
  768-pixel localization raster, segment voting runs again on a 1152-pixel
  raster. Its new boxes are scanned for retail symbols after detail recovery and
  decoded for the other linear formats (ITF of at least 8 digits). Synthetic
  sheets of small symbols 13043 -> 14006 of 21572 (every linear family);
  development photos 6735 -> 6747; no lost reads, at up to 1.5 % more time on
  the other development sets.
- The sheet tile pass no longer reports a symbol twice when a tile edge cut it
  into a shorter valid read (ITF digit pairs, a one-character Code 128): a
  tile read that contains the value of an overlapping read of the same format
  replaces it. Synthetic sheets: 10 such fragments fewer, every labelled read
  kept.
- Four-state and POSTNET symbols whose bars break up or merge are read more
  often: the half-size copy of a textured frame tries each of its thresholds
  until one reads, and where nothing reads, the longest rows of only some of a
  symbol's bars are extended to the bars' ends and read from gray levels.
  Generated postal symbols 201 -> 204 of 240 and 288 -> 299 of 320 at display
  width, no wrong reads; no new values on the development sets, 1-6 % more
  time when postal formats are selected.
- Sheets of small labels in very large photos are read in Medium: where nothing
  at all was read in a frame of more than 3000 pixels, segment voting runs again
  on a 1536-pixel raster and its new boxes are decoded for the linear formats
  other than retail (the gray-level readers past the first eight boxes only once
  one of them reads). Development photos 2819 -> 3011 labelled reads (Code 128
  label sheets) and 145 -> 415 outlined symbols, none lost; 5 % more time on the
  development photos and 2.5 % on large generated frames, about the same
  elsewhere. A read without a check character (Codabar, Code 39, ITF, MSI
  Plessey, 2 of 5, Pharmacode, Code 11) that lies on the bars of a Code 128 or
  Code 93 read is dropped as a misread of that symbol.
- PDF417 codes with a dark patch over the margin beside a start or stop
  pattern, such as a pen stroke, are found at full height again, as in 1.8.1: the
  search for the symbol's top and bottom crosses the patch instead of stopping
  there. 4 more of 2,233 PDF417 codes, none lost.
- Scans for PDF417 alone take 10 % less time: the slow re-read of blurred codes
  is skipped when the row indicators contradict the measured width or each
  other, which never led to a read.
- Code 128 and Code 93 symbols so blurred that each bar runs into the next
  character read more often from Medium up: the characters are chosen again so
  that the whole symbol, drawn and blurred, fits the photo. 35 more labelled reads
  on about 6,200 development images, most of them small labels in photos (711 to
  732 of 1,739), none lost and nothing new on images without a barcode; 0-4 % more
  time with every format selected.

## 1.8.1

Faster first-hit scans, an MCP server for AI assistants, a Python API reference
and a fix for bundlers that inline the JavaScript core into a `blob:` worker.
No API changes.

### Added

- Python: an MCP server for AI assistants, `tapirscan-barcode-mcp`, installed with
  `tapirscan[mcp]`. It scans images, generates SVG and PNG barcodes, and renders
  distorted test scenes. See the Python README.
- Python: an API reference, `bindings/python/API.md`, with every public function,
  class and field, generated from the docstrings by `scripts/python_api_reference.py`.
  CI checks that it is current.

### Changed

- From Medium up, inverted (light on dark) Code 128 and Code 93 barcodes are
  retried in images where nothing else was read, as retail barcodes already were.
- From Medium up, large images get the whole-image Code 39 sweep even when no
  retail format is selected, which finds more small Code 39 labels.
- Code 39, Code 93, DataBar, DataBar Expanded and rMQR can now end a first-hit
  scan early. From Medium up it also returns sooner when linear and 2D formats
  are selected together. An image with both a 2D code (such as QR Code or Data
  Matrix) and a linear barcode may now return the linear one.
- First-hit scans run the 2D readers before the linear sweeps, and QR Code before
  the other 2D readers, so QR codes are returned much sooner (about half the time
  in Medium and High in the browser build). Other 2D codes can take a few percent
  longer. An image with several 2D codes may now return its QR code.
  A first-hit scan that ends on a 2D read returns only that read, not any linear
  barcode found in the same image.
- DotCode can now end a first-hit scan early, which makes DotCode images up to a
  quarter faster in High.
- ITF and Codabar are now tried in the first localized pass of a first-hit scan and can
  end it once six rows agree, which makes their images about 40 % faster in Medium and
  High.
- In a first-hit scan, the group of 2D readers (Data Matrix, Aztec, PDF417 and others)
  stops at the first reader that reads when the groups run one after another, as in the
  WebAssembly build. Data Matrix images are about a quarter faster in Medium.
- EAN-8 is now tried in the first localized pass of a first-hit scan and can end it, which
  makes EAN-8 images up to four times faster in Medium when 2D formats are also selected.

### Fixed

- JavaScript: the core scanner now loads when a bundler inlines it into a `blob:`
  worker. Relative `wasmBaseUrl` values resolve against the page origin there,
  and `loadWasm` alone is enough. Before, both failed with "Invalid URL".

## 1.8.0

A first-hit scan option, styled QR codes, QR payload builders, a Python format
enum and fixes for non-ASCII text. Writer users and a few others need changes:
[upgrading from 1.7.0](docs/API_MIGRATION.md#upgrading-from-170).

### Added

- A per-call `stopAfterFirst` (`stop_after_first`) scan option in every binding,
  off by default: `scan` and `inspect` return at most one barcode. The search
  ends early for 2D codes and for well supported EAN-13, UPC-A and Code 128
  reads; other formats are scanned as before and cut to one result.
- Retail barcodes in color images: additional retries recover some more reads.
  In Medium, disputed reads are checked against the original pixels.
- Python: `tapirscan.BarcodeFormat`, an enum of the format names, accepted
  wherever a format is named, including by the writer
  ([#2](https://github.com/kleinicke/tapirscan/issues/2)).
- Writer: styled QR Codes in `tapirscan/write` (JavaScript) and `tapirscan.write`
  (Python): `moduleShape` / `module_shape` (`square`, `rounded`, `dots`),
  `eyeShape` / `eye_shape` (`square`, `rounded`, `circle`), `eyeColor` /
  `eye_color` and a centred `logo` (raw RGBA, at most 4096 * 4096 pixels; it
  makes error correction level H unless `ecc` is given), for `image` and `svg`.
  Only square eyes are read by every reader: OpenCV's detectors do not read
  `rounded` or `circle` eyes (Tapirscan, zxing-cpp and zbar do). A color with
  alpha is composited over the background, which is composited over white, for
  the 3:1 contrast check. Styles with too little
  contrast, a logo that hides finder, timing or format modules or too much of the error
  correction, and styles on other formats are `invalid_option`. See
  [Styled QR codes](docs/GENERATING_BARCODES.md#styled-qr-codes).
- Writer: `verify` in both bindings renders a code at 2.5, 3 and 4 px per module,
  upright and rotated 15 degrees, with and without a mild blur, and reads each
  render back with the Tapirscan scanner (loaded only when `verify` is called).
  It is a self-check, not a replacement for testing on target phones.

- Writer: QR payload builders, `writer.payload.wifi({ ssid, password, security,
hidden })` in JavaScript and `payload.wifi(...)` in Python, and likewise
  `url`, `vcard`, `mecard`, `mailto`, `matmsg`, `tel`, `sms`, `geo`, `event`,
  `epc` (Girocode), `swiss_qr` / `swissQr` and `upn_qr` / `upnQr`. They return the
  text to encode as a QR Code, reject invalid input with `invalid_data` or
  `invalid_option` and escape each format. The variants `SwissQR` and `EPCQR`
  fix error correction level M and the size limits; `swiss_cross` /
  `swissCross` draws the Swiss cross on a `SwissQR` code in `image` and `svg`;
  the encoder picks the smallest version that carries it (10 for a short bill;
  12, 14 and 16 are skipped). Rust: `Options::swiss_cross`. Pixels sent to the
  writer ABI without `logo_width` and `logo_height` are an `invalid_option`.
  The pure Rust logic is `tapirscan_write::payload`. See
  [QR payloads](docs/GENERATING_BARCODES.md#qr-payloads).
  The builders are strict and never alter input: a key given twice, a list where
  one value is expected (or a bare string where a list is expected), text
  outside ISO 8859-2 (`UPNQR`) or the Swiss Latin set, a lone surrogate, a Swiss
  bill over 997 UTF-8 bytes and event times such as `12:345Z` are errors; line
  breaks are normalised to LF; all-hex Wi-Fi SSIDs and passwords are quoted; an
  EPC `RF` reference must be a valid ISO 11649 reference; `geo` `query` is a
  documented vendor extension. Limits: vCard and VEVENT lines are not folded at
  75 octets, events have no `UID` / `DTSTAMP` unless given (strict importers may
  require them), `url` and `tel` are checked loosely, the Swiss K address is
  still written although guidelines v2.4 removed it, and no byte-exact UPN QR
  specimen was available (layout and control sum follow the ZBS standard).
  Specification rules: the Swiss character set is that of guidelines 4.1.1, a
  QR-IBAN or QRR needs `CHF`, amounts have no leading zeros (`0.00` is only for
  the "DO NOT USE FOR PAYMENT" notice), a UPN reference has no spaces and UPN
  text no leading or trailing spaces, a WPA password is 8 to 63 UTF-8 bytes (or
  64 hex) and SAE 1 to 128, `tel` writes `#` as `%23`, and `host:port` is not a
  URL. JavaScript and Python write numbers as the same plain decimal text. The
  Wi-Fi quoting of numeric values follows ZXing and is not verified on devices.

### Fixed

- Writer: non-ASCII text came back garbled (`cafÃ©`) from Data Matrix, PDF417,
  MicroPDF417, Aztec, MaxiCode, DotCode and Code 128, because the UTF-8 bytes
  were written without saying so.
- Reading text without an ECI: Western European text in QR Codes could come back
  as Japanese (`Straße` as `Straﾟe`). UTF-8 in Data Matrix, PDF417, MicroPDF417,
  Aztec, MaxiCode and DotCode came back garbled (`StraÃŸe`). Windows-1252
  punctuation such as `’` and `€` is now read.

### Changed

- Python: `barcode.format`, `composite.linear_format` and `ScanEntry.format` are
  `BarcodeFormat` members. They still equal their names; `repr` differs.
- Reading Japanese text without an ECI needs two kanji or kana in a row, or three
  half-width kana. Shorter pieces, such as the `円` in `100円`, are now read as
  Windows-1252. `payload_bytes` has the bytes.
- Reading binary data without an ECI from Data Matrix, PDF417, MicroPDF417,
  Aztec, MaxiCode, DotCode and Micro QR: `text` is no longer always one character
  per byte, so use `payload_bytes` to get the bytes.
- Writer: non-ASCII text is now written as ECI 26 (UTF-8) in QR, rMQR, Data
  Matrix, PDF417, MicroPDF417, Aztec, MaxiCode, Han Xin and DotCode, unless
  `eci`, `multibyte`, `gs1` or a `variant` says otherwise. Code 128 writes it as
  ISO 8859-1 and rejects other characters with `invalid_data`. This applies to
  JavaScript and Python strings and Rust's `encode_str`; bytes and ASCII text
  give the same symbols as before. zxing-cpp misreads most MicroPDF417 symbols
  with this ECI. See
  [non-ASCII text](docs/GENERATING_BARCODES.md#non-ascii-text).
- Writer ABI version 11 (was 8): new request keys `text`, `module_shape`,
  `eye_shape`, `eye_color`, `logo_*` and `swiss_cross`, and the operation
  `payload`; logo pixels travel in the request's pixel buffer.
- Rust: `RenderOptions` is no longer `Copy` (its style can own the logo pixels);
  pass it by reference or clone it.

## 1.7.0

The scanner API only changes in some structured content fields. The writer has a
new, incompatible scene API; see
[upgrading from 1.6.0](docs/API_MIGRATION.md#upgrading-from-160).

### Breaking changes

- Structured content: some fields of formerly experimental kinds are renamed.

  | Kind              | Before                                     | After                                            |
  | ----------------- | ------------------------------------------ | ------------------------------------------------ |
  | `Leitcode`, `DPD` | `postcode`                                 | `postalCode`                                     |
  | `Mailmark2D`      | `returnPostcode`, `returnToSender`         | `returnPostalCode`, `serviceType`                |
  | `EPCPayment`      | `name`, `purpose`, `text`                  | `creditorName`, `purposeCode`, `message`         |
  | `UPNQR`           | `payerIban`, `payerReference`, `payerName` | `debtorIban`, `debtorReference`, `debtorName`    |
  | `UPNQR`           | `payerStreet`, `payerCity`                 | `debtorStreet`, `debtorTown`                     |
  | `UPNQR`           | `name`, `street`, `city`                   | `creditorName`, `creditorStreet`, `creditorTown` |

  The `UPNQR` `amount` is now a decimal number such as `12.50` with `currency`
  `EUR` (was eleven digits of cents), and both are absent for a blank amount.

- Structured content: `SwissQRBill`, `EPCPayment`, `HIBC`, `UPNQR`,
  `Mailmark2D`, `UPUS10` and `DPD` check more of their standards, so some
  malformed texts that had content are now plain; see
  [validation](docs/CONTENT.md#validation).

- Writer ABI 8 replaces ABI 2: rebuild the writer library or WASM with the
  bindings.
- Writer: `scene()` is exact and draws nothing at random on its own. Every code
  needs `at`. The new `randomScene()` (JavaScript), `random_scene()` (Python),
  `augment::random::scene` (Rust) and ABI operation `random_scene` draw the open
  options from a seed and return an exact scene that you can store, edit and
  render. `random`, `randomEffects`, codes without `at` and a number of
  occluders move there. Random scenes no longer rotate codes in the image plane,
  and seeds give other scenes than before.
- Writer: renamed or replaced scene options (JavaScript names; Python and the
  ABI follow):

  | Before               | After                                     |
  | -------------------- | ----------------------------------------- |
  | `modulePx`           | `moduleSize`, also in the ground truth    |
  | `color: true`        | `channels: 4`                             |
  | label `"none"`       | label `"transparent"`                     |
  | `occlude: 2`         | `occluders: [{ kind, at, size }]`         |
  | `shine`              | `specular: { strength, position, width }` |
  | `glare: 0.5`         | `glare: { strength, x, y, radius }`       |
  | `halftone` in pixels | `halftone` as a period in modules         |

- Writer: `damage` is the damaged share of the symbol area (flipped cells only
  with `damageKind: "cells"`) and `gradient` keeps the mean brightness.
- Writer: every option has one range, and a value outside it is an
  `invalid_option` error instead of being clamped or ignored. This includes a
  module size that is not above 0 and a non-finite rotation. Images are limited
  to 16384 pixels a side.
- Writer in Rust: `render::gray`, `render::rgba` and `svg::to_svg` return a
  `Result`, and `RenderOptions::module_size` and `bar_height` are `Option<f32>`.
  `rotation` is `rotate`; the `Code` fields `center`, `module_px`, `curvature`,
  `mirrored`, `inverted`, `occlusions` and `shine` are `at`, `module_size`,
  `curve`, `mirror`, `invert`, `occluders` and `specular`; `Scene::color` is
  `channels`; code colors are RGBA. Build codes with `Code::new(symbol, x, y)`.

### Added

- Writer: exact output size with `width` and `height` (pixels, after rotation)
  and `snap` for whole pixels per module; see
  [exact output size](docs/GENERATING_BARCODES.md#exact-output-size). One side
  keeps the aspect ratio; both make a linear code fill the image and center
  anything else on padding.
- Writer: physical module size with `moduleMm` and `dpi` (the SVG gets its size
  in millimeters; PNG files carry no resolution metadata) and `padding` in
  pixels around the image.
- Writer: optional human-readable text (`human_readable` / `humanReadable`) in a
  built-in font, the same in PNG, SVG and scenes, with the GS1 layout for EAN,
  UPC and add-ons (also on the linear part of a GS1 Composite), extended guard
  bars on EAN/UPC symbols (`guard_bars` / `guardBars`, on unless set to false)
  and Code 39 `asterisks`. Symbols report the printed line as `printed` beside
  the scanned `text`, and so does scene ground truth.
- Writer scenes: transparent backgrounds and `RRGGBBAA` colors, crumpled paper,
  codes on displays, drawn bottles, codes partly off the canvas (random scenes),
  kinds of damage and occluders, paper grain, ragged edges, faded ink, a movable
  shadow and gradient, chromatic aberration, warmth and tint, a seed per code,
  and a `flatten` helper for transparent renders.
- Writer scene ground truth: `outline` (the symbol edge following curve, warp
  and crumple), `covered` (share under occluders) and `visible`.
- Structured content: all kinds and their field names are now stable. New
  fields: street, building number, postal code and town of structured
  `SwissQRBill` addresses; `HIBC` `expiryFormat`, `manufactureDate` and
  `supplemental`.
- Datalogic 2 of 5 (`Datalogic25`, opt-in), read and written.
- `DotCode` reading (opt-in; the writer already drew it): turned and inverted
  symbols, 5 to 200 dot columns and rows. Mirrored symbols are not read, and
  small, blurred or merged dots are missed more often than other 2D codes,
  most of all in Low, which searches with fewer thresholds.

### Changed

- `MicroPDF417` is no longer marked experimental. It stays opt-in: no format
  group includes it. [Its limits](docs/FORMATS.md#micropdf417) are listed with
  the formats.
- `MicroPDF417` and GS1 Composite reading follows the module width as it changes
  along a row: symbols turned about their vertical axis, which were mostly missed
  from about 30 degrees, are now read up to about 50 degrees in rendered tests.
- Writer: `MicroPDF417` symbols whose data starts in byte compaction state the
  latch (901) where the symbol has room. Byte compaction is the symbology's
  default, but some other readers assume PDF417's text compaction and returned
  wrong text. Such symbols have other codewords than before.
- Writer scenes: a `curve`d label now looks like one on a bottle. The middle
  column keeps its shape, the top and bottom edges curve towards each other at
  the sides, and the sides are shaded (`sideShade`). The same input gives other
  pixels than before, and 2D and postal codes on strong curves read somewhat
  less often (Han Xin most, from about 55 degrees).
- Writer: `image` and `svg` now agree on the size for fractional module sizes,
  and the SVG of a rotated code is centered like the image.
- Python writer: `WrittenImage.pixel_image()` composites transparent pixels over
  white.

### Fixed

- Structured content: VINs with the letters R to Z in weighted positions were
  checked with wrong letter values, so valid VINs had no content and some
  invalid ones did.
- Structured content: `AAMVA` licenses lost the first element of a subfile in
  some layouts, and `DL` or `ID` inside a value could cut it.
- Structured content: `HIBC` supplemental data and secondary data with a `/`
  link character were read wrongly.
- Writer: random scenes no longer override a value you set to its default, such
  as `contrast` 1 or `damage` 0.
- Writer: a `DotCode` macro message that implies its trailer no longer encodes
  the trailer a second time.
- EAN-13, UPC-A and EAN-8 symbols with a left digit clearly printed in the
  wrong (even) parity where only odd parity is allowed are no longer read. For EAN-13 that is
  the first left digit, for EAN-8 any of the four.

## 1.6.0

Native consumers must rebuild for ABI 8, and a scanner with default options now
reads the `common` formats, which takes longer per frame than the retail
formats of 1.5.0. Select `retail` to keep the previous behavior. Reads, geometry
and timing can differ from 1.5.0. See the
[migration notes](docs/API_MIGRATION.md#upgrading-from-150).

### Breaking changes

- **The default formats are now `common` in every binding**, no longer
  retail only: EAN13, UPCA, EAN8, UPCE, Code128, Code39, ITF, QRCode and
  DataMatrix. **Scanning with the defaults takes noticeably longer per frame.** If you only need EAN/UPC, select
  `retail` explicitly to keep the previous behavior and speed.
- Format masks are 64-bit in every binding. Native consumers must rebuild for
  ABI 8 (`uint64_t` format fields and masks; every structure starts with a
  `struct_size` the caller sets, so later fields can be added without a new
  ABI); the raw
  WebAssembly adapter is ABI 4 and takes masks as low and high 32-bit halves.
  Existing formats keep their bits, the EAN add-on policy stays a separate
  option, and the JavaScript API is unchanged. See the
  [migration guide](docs/API_MIGRATION.md).

### Added

- A barcode writer, separate from the scanner: `tapirscan/write` in JavaScript
  (its own `wasm/write.wasm`, loaded on first use) and `tapirscan.write` in
  Python wheels. It draws every format the scanner reads, GS1 Composite
  components, application variants such as ITF-14 and SSCC-18, and `DotCode`
  and `DXFilmEdge`, and builds synthetic test scenes with ground truth. The
  writer API is a preview and may still change in minor releases. Every
  rejected payload or option is a `WriteError` with a code shared by Rust,
  JavaScript and Python (`invalid_data`, `data_too_long`, `invalid_option`,
  `unsupported`, `internal`); unknown option names, wrongly typed values,
  `image` channel counts other than 1 and 4, and scene colors that are not
  opaque are errors. A seeded image or scene repeats exactly with the same
  writer build; native builds on other platforms may differ slightly. See
  [Generating barcodes](docs/GENERATING_BARCODES.md).
- Royal Mail 4-State Customer Code (`RM4SCC`, bit 4294967296), `KIX`
  (8589934592), `AustraliaPost` (17179869184), `JapanPost` (34359738368) and
  `IntelligentMail` (68719476736). They are selected only by name and share one
  bar reader, so selecting several costs about as much as one. `RM4SCC` text is
  reported without the verified check character. `KIX` has none: it reads only
  Dutch address-shaped text from rows with a quiet zone at both ends. See
  [the format notes](docs/FORMATS.md#four-state-postal-codes).
- Han Xin Code (`HanXin`, bit 137438953472), versions 1 to 84, selected only by
  name. The Unicode, GS1 and URI modes are not read, and strong perspective
  loses large symbols. See [the format notes](docs/FORMATS.md#han-xin-code).
- Telepen (`Telepen`, bit 268435456) and rectangular Micro QR (`RMQRCode`, bit
  2147483648), selected only by name. `TelepenNumeric` reads ASCII-start
  Telepen labels as digit pairs.
- Experimental MicroPDF417, selected explicitly as `MicroPDF417`, including
  symbols tilted away from the camera. It is not in `all` or `2D`.
- Experimental `ScanSession` in the JavaScript, Python, Java, Android, Swift,
  Flutter, C++ and Rust bindings: it keeps the state of a scanning workflow
  (duplicates, quantities, undo). Every binding accepts a decoded barcode; see
  [scan sessions](docs/SCAN_SESSIONS.md).
- Experimental camera controls in JavaScript: zoom, torch, continuous focus and
  tap-to-focus where the browser supports them. iPhone and iPad browsers
  (WebKit) support zoom and torch but no focus controls. `CameraScanner` asks
  for continuous autofocus by default (`autoFocus: false` turns it off).
- Python wheels and native release archives for Linux on musl (Alpine 3.13+ and
  other musl 1.2+ distributions) on x86_64 and ARM64, a `win_arm64` wheel and a
  `windows-arm64` native library, which the Dart build hook downloads.
- Android: the AAR also ships `armeabi-v7a` and `x86` libraries and supports
  API 21+ (was API 24+, 64-bit only). Apps with minSdk 21 to 23 need core
  library desugaring for `Optional`. Flutter builds for 32-bit Android, and the
  release adds `android-arm` and `android-ia32` native archives. The C ABI and
  the C++ wrapper build on 32-bit targets; sizes that do not fit the address
  space return `TAPIRSCAN_ERROR_ARGUMENT`.
- Postal formats `Mailmark` (Royal Mail 4-state C and L, bit 549755813888),
  `POSTNET` (4398046511104), `PLANET` (8796093022208) and `KoreaPost`
  (2199023255552), and `Code11` (1099511627776). All are opt-in: selected only
  by name, in no group, not even `all`. Selections without them run no extra
  work. See [the format notes](docs/FORMATS.md#format-matrix).
- GS1 Composite (`GS1Composite`, bit 17592186044416, opt-in): an EAN/UPC,
  DataBar, DataBar Expanded or GS1-128 symbol with its CC-A, CC-B or CC-C
  component is reported once, as the combined GS1 element string of both parts
  (ISO/IEC 24723), with `composite` naming the linear symbol's format and
  where its element string ends. A DataBar or GS1-128 symbol takes a component
  only when its linkage flag is set. Selecting it also reads the linear
  symbol's format. See [the format notes](docs/FORMATS.md#gs1-composite).
- Experimental content kinds `Leitcode`, `Identcode`, `UPUS10`, `DPD`,
  `UPNQR` and `Mailmark2D`. Barcode content now also uses the barcode's format:
  14 ITF digits are a GTIN-14 (`GS1`) when the GS1 check digit holds, else a
  Deutsche Post `Leitcode`. C adds `tapirscan_parse_barcode_content`; the other
  bindings use it in their barcode overloads. Variants such as ITF-14, SSCC-18
  and LOGMARS stay settings of their symbology, not formats; see
  [the content notes](docs/CONTENT.md#variants-of-a-symbology).

### Reading

- QR codes: more large symbols on paper that is not quite flat, more symbols
  seen at a steep angle, more symbols beside an already read one and on sheets
  of several codes, and more large symbols in frames up to Full HD. High and
  Very High also try one more threshold on frames with finder patterns, which
  mostly helps synthetic codes with cropped quiet zones. Medium retries large
  symbols whose data did not decode. The sheet cases cost High more time on large frames it already reads fully.
- Data Matrix: more small symbols in busy frames and more symbols in frames
  where nothing was read, from Medium up, and High no longer misses frames
  that Medium reads. Frames without a code cost Medium a little more time, large unread frames most. High and Very High list a few more
  undecoded Data Matrix candidates.
- Medium reads more of what High reads: PDF417 symbols the row reader cannot
  finish (large label photos take longer where this applies), and
  Micro QR and DataBar symbols in frames where nothing was read, which adds a little time to such frames. MaxiCode and Micro QR symbols that are found but not
  read get a crop retry.
- Sheets of many small linear symbols: when a frame above 1536 pixels already
  read at least six distinct values, Medium, High and Very High scan it again in
  overlapping tiles with the selected non-retail linear formats, which reads more symbols and takes longer on such sheets.
- Very small EAN-13 and UPC-A symbols (about one pixel per module): Medium
  rescans unread boxes from enlarged crops.
- Low reads more Data Matrix, QR and blurred, oversampled or faint EAN/UPC
  symbols. Medium also retries Micro QR evidence, loses fewer linear reads when
  more formats are selected, and reads more UPC-E.
- Code 128: FNC3 sets reader initialization (`readerInitialization` true) and
  is not part of the text; FNC2 is dropped from the text.
- MSI Plessey (opt-in) tolerates more bar spread from print gain at about 3
  pixels per module, which Belgian pharmacy CNK labels need. Low no longer
  returns the same MSI symbol twice.

### Speed and reliability

- Faster Low and Medium, most for QR-only scans, large retail photos and selections with several 2D formats. Low retail scans take as long as before.
- Browser scanners recover instead of failing for good: a WASM engine failure
  (out of memory, stack overflow) fails that one scan and the next scan starts a
  fresh engine, also in the core `Scanner`; a worker that reports an error after
  loading is replaced on the next scan. `CameraScanner` skips a failed frame and
  stops only when the scanner is disposed or after three failures in a row.
- Faster first frames and video hand-over in the browser: an idle scanner warms
  up once loaded in Low and Medium, so its first camera frame takes much less time; `<video>` and `VideoFrame` inputs reach the worker as `VideoFrame`s, which is faster. Results are unchanged.
- `CameraScanner` pauses scanning while the video is paused in Safari too, and a
  custom worker file that imports the worker module with a top-level `await` no
  longer leaves the scanner waiting forever.
- The Vite development server setup note and the worker start error cover Vite 5
  too: it needs the same `optimizeDeps` line.

### Fixed

- JavaScript: an error thrown while the browser worker reads image rows is
  passed on unchanged instead of being reported as a scanner engine failure.
- Far fewer false EAN-8 and UPC-E reads on postal barcodes, in every selection
  that includes retail formats: reads of about one pixel per module are dropped
  when the bars change along their own height. A very small share of real reads
  of that size is lost.
- Retail polygons keep the scan line's axis only within four degrees of the
  bars, and DataBar Expanded joins stacked rows only when they lie under the
  rows above, so rotated reads no longer report tilted or trapezoid outlines.
- A linear read's outline is no longer turned away from the bars when their
  spacing happens to match the samples that estimate its angle.
- Far fewer wrong `DataBar` values from stacked DataBar Expanded and stacked
  DataBar symbols: a `DataBar` half is only accepted when its characters have the
  module width of its finder, and a stacked half seen on only two rows only
  joins one whose module widths change alike.
- No more garbled `DataBarExpanded` values from turned or scaled stacked symbols: rows are joined only when each is read in the direction a
  stacked symbol prints it.
- `DataBarExpanded` symbols with a further element after a letter field, such
  as company or logistics data (AI 90–99, 240, 8005), are read instead of
  being dropped.
- No more wrong `DataBar` values from mirrored stacked DataBar halves on dense sheets: a mirrored pair is only taken when no upright pair is found.
- Stacked DataBar, stacked DataBar Expanded and their GS1 Composites read far
  more often when the image is turned or sheared a few degrees, in every mode,
  and their outlines follow the bars instead of an axis-aligned box.

## 1.5.0

Native consumers need no rebuild: ABI 7 is unchanged. `1D` and `all` also read
GS1 DataBar Limited, and `2D` and `all` also read Micro QR. Swift calls in `async` code need
`await`, Rust code that builds or fully destructures result structs needs a
small change, Java record patterns of `Barcode` need the new component, and
exhaustive switches over formats and content kinds need the new members. Apps
that switch on `content.kind` can see new kinds. Reads,
geometry and timing can differ from 1.4.0. See the
[migration notes](docs/API_MIGRATION.md#upgrading-from-140).

### New

- Dart and Flutter package (preview) on pub.dev, over the C library through
  `dart:ffi`. Its build hook downloads a prebuilt library for 64-bit Android,
  iOS, macOS, Linux and Windows, or builds from source in a checkout; it is tested on macOS arm64, Linux x86_64 and
  an Android arm64 emulator. `scan` runs on a background isolate. See its
  [README](bindings/flutter/README.md).
- Prebuilt native libraries on each GitHub release: a zip per platform with the
  library, the C and C++ headers and a CMake package, the Android AAR and the
  Swift XCFramework, so C, C++, Java, Swift and Android apps need no Rust.
- GS1 DataBar Limited (`DataBarLimited`, in `1D` and `all`) and Micro QR M1–M4
  (`MicroQRCode`, in `2D` and `all`). Selecting `QRCode` alone reads no Micro
  QR.
- Opt-in formats, read only when selected by name: Extended (full-ASCII) Code 39
  (`Code39Extended`), IATA 2 of 5 (`IATA25`), Matrix 2 of 5 (`Matrix25`),
  Industrial (Standard) 2 of 5 (`Industrial25`) and Laetus Pharmacode
  (`Pharmacode`). No preset, `all` included, selects them.
- Codabar barcodes report their start and stop characters, such as `"AB"`, in the
  new optional result field `codabarStartStop` (`codabar_start_stop` in Python,
  Rust, C and C++); `text` still omits them. C reads it with the new
  `TAPIRSCAN_FIELD_CODABAR_START_STOP`; header, bindings and library must come
  from the same release.
- Structured content: new kind `ISBN` for 978 and 979 EAN-13 digits (not
  979-0 ISMN) and written forms such as `ISBN 978-…`, `ISBN-10: …` and
  `urn:isbn:`, with the fields `isbn13` and `isbn10`. More payloads have
  content: `www.` addresses and
  `URLTO:`/`MEBKM:` bookmarks (`URL`, with a `title`), bare e-mail addresses and
  `SMTP:` (`Email`), `mms:` links (`SMS`, which now keeps a `subject`) and
  `BIZCARD:` contacts. Leading whitespace no longer hides a prefix. `http(s)`
  URLs need a host and no whitespace, `SMTP:` needs a valid address, an empty
  `TEL:` has no content, and an ISBN label that names the length needs that
  many digits.
- Swift: `scan` and `inspect` for pixel arrays and `CGImage` have `async`
  overloads that run on a detached task. In async code Swift selects them, so
  existing calls there need `await`.
- Rust: the result structs `Barcode`, `ScanResult`, `InspectionResult`,
  `StructuredAppend`, `UndecodedRegion`, `Diagnostics`, `Content` and `Field`
  are `#[non_exhaustive]`, so later fields are not breaking changes. Get them by
  scanning, deserializing or `parse_content`.
- JavaScript: `tapirscan/browser/low`, `/medium`, `/high` and `/very-high` emit
  one mode's WASM into application builds instead of all eight files.
- JavaScript: `tapirscan/support` exports `browserSupported()` and
  `wasmSupported()`, which report whether a runtime can scan; the module imports
  nothing else. Scanners created where WebAssembly SIMD (or a browser's module
  workers, `OffscreenCanvas` or `createImageBitmap`) is missing download nothing and reject with the
  `ScannerError` code `"unsupported"`.
- JavaScript: the browser `worker` option starts the scanner's worker from
  application code, with the new `tapirscan/browser/<mode>/worker` modules, so
  Angular production builds can bundle it.
- JavaScript: `tapirscan/camera` (preview) adds `CameraScanner`, an optional
  camera loop for any browser scanner, with `scanInterval`, a scan `region`, the
  torch and camera choice. `onDetect` fires once per appearance of a barcode,
  after `confirmations` consecutive reads. Pausing the `<video>` pauses
  scanning. Without `onError`, failures go to `reportError`. `start()` waits for
  a camera request of an earlier call that is still pending.

### Scanner behavior

Read comparisons below describe the development evaluation sets. They do not
guarantee that every symbol of these kinds is read on an arbitrary image. See the
[evaluation protocol](docs/BENCHMARKS.md).

- EAN-2 and EAN-5 supplements (`eanAddOnPolicy` `read` and `require`): other
  formats read exactly as with `ignore` (before, `read` lost Code 128, Code 93,
  Code 39, Codabar and ITF reads and took longer). Supplements are read next to
  more blurred, low-resolution and perspective-distorted EAN/UPC symbols, and
  reported only when two independent reads agree.
- Read small, densely packed QR codes, such as label sheets with dozens of
  symbols, in every mode; High and Very High read more QR codes in shaded or
  blurred photos.
- Medium, High and Very High read a second QR code beside one already read
  whose small finder pattern the first pass missed, as in 4K video frames.
- Read small QR codes over a wider range of sizes and rotations, also in frames
  resampled to another aspect (a 4:3 camera image stretched to 16:9) or seen at
  an angle.
- Read sheets with more than two dozen Data Matrix, Aztec or linear symbols
  (EAN/UPC, Code 128, Code 39, Code 93, ITF, Codabar, DataBar) per frame, in
  every mode. Frames without such sheets scan as fast as before.
- Read single small Aztec symbols at more rotations, and large full-range Aztec
  symbols that are slightly turned or warped. High and Very High read Data
  Matrix symbols squashed to 0.6 of their width, and more EAN-13 symbols on
  label sheets.
- Fewer wrong Code 39 characters in blurred symbols at about one pixel per
  module.
- ITF reads need one narrow/wide model across the symbol, and yield to Code 39
  where the same bars form better-fitting Code 39 characters, so Code 39, Code 32
  and PZN symbols cut by a crop or the image edge are no longer read as ITF.
- Read Code 39 and Codabar symbols with one or two data characters (they need
  full ten-module quiet zones), Code 93 and Code 128 symbols with ink spread,
  and Code 93 with three-module quiet zones or perspective-scaled stop
  characters.

### Fixed

- JavaScript: creating a browser `Scanner` without `wasmBaseUrl` no longer
  throws in Deno without `--location`.

### Performance

- Low and Medium scan as fast as 1.4.0, and frames with QR codes up to about 4%
  slower. High and Very High take about 6–11% longer when QR Code or Data Matrix
  is selected and are unchanged with only linear formats. These are WebAssembly timings in
  Chrome on the development evaluation sets; other images, devices and format
  selections can differ.
- Micro QR in `2D` and `all` makes Low and Medium about 3–5% slower on QR
  images with those selections.

### Packaging

- Python: wheel builds, including from a `TAPIRSCAN_NATIVE_DIR`, need the
  `native-build.json` that `scripts/build_native.py` writes beside the library,
  and fail if the library was built from other sources.
- Concurrent native and WASM builds of one checkout wait for each other.

### Docs

- Browser deployment, camera recipes, and migration guides from ZXing, ZBar,
  Quagga, html5-qrcode and flutter_zxing.

## 1.4.0

Native consumers must rebuild for ABI 7; existing C, C++, Java, Python and
JavaScript calls keep working. Rust code that builds `ScannerOptions` with every
field or matches `Format` exhaustively needs a small change. Reads,
geometry and timing can differ from 1.3.0. See the
[migration notes](docs/API_MIGRATION.md#upgrading-from-130).

### New

- Swift package (iOS 15+, macOS 12+) and Android AAR (API 24+, arm64-v8a and
  x86_64), built from source with `scripts/build_apple.py` and
  `scripts/build_android.py`. Both scan camera frames in place: bi-planar YUV
  `CVPixelBuffer`s on Apple platforms, CameraX Y planes on Android.
- Structured content in every binding: GS1 element strings and Digital Link,
  URLs, email, phone, SMS, geo, Wi-Fi, contacts, calendar events, Swiss
  QR-bills, EPC payments, HIBC, VINs and AAMVA driver's licenses. Every binding
  except JavaScript adds `parse_content`; JavaScript, Python, Rust and Swift
  barcodes also carry `content`. Every JSON form of a barcode (Rust serde, the C scan JSON, Python
  `as_dict()`, JavaScript) includes `content`. Swiss
  QR-bill, EPC, HIBC, VIN and AAMVA parsing is experimental. See
  [structured content](docs/CONTENT.md).
- Opt-in formats `Code32` and `PZN` (pharmacy numbers in Code 39) and
  `MSIPlessey` (with a mod-10 check digit). No preset, `all` included, selects
  them; C adds `TAPIRSCAN_FORMATS_OPT_IN`. See
  [format coverage](docs/FORMATS.md#pharmacy-numbers-in-code-39-code32-pzn).
- PDF417 reads Macro PDF417 control blocks (reported as structured append),
  ECI 925 and 926.
- Images up to 256 megapixels and 65,535 pixels per side (was 32 megapixels).
  Images above 32 megapixels are scanned as an area-averaged grayscale copy, with
  results in the supplied image's coordinates.
- Python: `tapirscan.scan_many(images, ...)` scans a batch on worker threads and
  returns results in input order.
- Browser: `scan(pixels, { transfer: true })` hands the pixel buffer to the worker
  instead of copying it; the buffer is detached.
- Rust: `Format` and `ContentKind` are `#[non_exhaustive]`, and `Format::ALL` is
  a slice, so later formats and kinds are not breaking changes.
- Rust: `Image::try_from(&dynamic_image)` borrows an 8-bit `image::DynamicImage`
  without copying, and `Format` implements `Display` with the names used by every
  binding (`EAN13`, `QRCode`).

### Scanner behavior

Read comparisons below describe the development evaluation sets. They do not
guarantee that a higher effort mode reads every symbol a lower mode can read on
an arbitrary image. See the [evaluation protocol](docs/BENCHMARKS.md).

- **Linear formats** read nearly the same whatever else is selected, follow rotated
  and warped bars from Medium up, and find small Code 128 fields on large label
  photos and sheets far more often. ITF tolerates ink spread. Codabar and
  Code 93 selections without retail formats read at least what Low reads from
  Medium up. High and Very High read at least what Medium reads on Code 128,
  Code 39 and ITF, including small fields on large label sheets. From Medium up,
  boxes where a symbol was seen but not read get the extra work Low spends there,
  and selections with retail and other linear formats read rotated UPC-E that
  only Low read before.
- **Retail:** High and Very High read at least what Medium reads on retail
  photos. Medium reads more labels on large photos with many EAN-13 or UPC-A
  symbols. Low no longer reports a UPC-E or EAN-8 decoded from part of an EAN-13
  or UPC-A it also reads.
- **QR Code** reads more distorted, blurred, shadowed, tiny and large-frame
  symbols. In mixed selections QR runs as its own reader group and reads
  almost like a QR-only scan. Once Low has read two QR symbols, it searches as
  long as Medium for more. Reading EAN add-ons does not change 2D reads; it
  only adds supplement decoding time.
- **Data Matrix** reads more phone photos, industrial marks and foreshortened,
  tiny, blurred and large close-up symbols.
- **PDF417** reads more perspective, blurred and border-clipped symbols. When two
  different payloads decode at the same place, the one needing more corrections
  is dropped.
- **Aztec** reads small symbols from Medium up.
- **MaxiCode:** High and Very High retry large unread frames on reduced copies,
  as Medium does.
- **Textures:** the tested striped, checkered, ringed and noisy backgrounds no
  longer produce false linear reads, and the QR, Aztec and MaxiCode finders bound their
  work on such textures instead of taking seconds per frame. A frame whose finder
  budget binds is reported as unfinished.

### Performance

- Native builds (C, C++, Java, Python, Rust, Swift, Android) run a scan's 1D
  formats and enabled 2D readers on separate threads. Threaded and sequential
  results matched in the development comparisons. See the
  [input and threading guidance](docs/PERFORMANCE.md).
  The scanner option `parallel` turns this off per scanner, and
  `TAPIRSCAN_THREADS=1` for the process. In C, the new
  `tapirscan_scanner_options.parallel` field is zero
  (`TAPIRSCAN_PARALLEL_DEFAULT`) when an initializer leaves it out. Rust
  `ScannerOptions` literals need `..ScannerOptions::default()`. Python's `scan_many` defaults to
  `parallel=False`, since its worker threads already keep the cores busy.
- WebAssembly stays single-threaded.
- x86-64 native libraries target x86-64-v2 (SSE4.2, POPCNT).
  CPUs without x86-64-v2 support can now fail with an
  illegal instruction; see [migration notes](docs/API_MIGRATION.md#upgrading-from-130).
- Faster QR, Aztec, Data Matrix and PDF417 search and retail localization, with
  unchanged results in the paired development comparisons for those optimizations.
- High and Very High run more recoveries and can take noticeably longer on frames
  they leave unread, especially with `all` formats.
- When QR shares the scan with other formats, High and Very High run the
  foreground-threshold and equalized/inverted QR recoveries on frames above
  262,144 pixels only where a QR candidate stayed unread. This saves recovery
  work but can miss symbols that leave no candidate; see the
  [development comparison](https://github.com/kleinicke/tapirscan/commit/a20fae3).
- QR-only scans in High and Very High were slower than in 1.3.0 on the
  [tested retail photos without QR codes](https://github.com/kleinicke/tapirscan/commit/107c3b8).
- Cheaper inputs: Python converts BGR, float and tensor inputs faster (CUDA
  tensors on the GPU) and scans immutable `bytes` in place; Python and Java reuse
  one pixel buffer per scanner; browsers copy `ImageData` as bytes and decode
  large `Blob`s in bands; WebAssembly streams images above 32 megapixels into a
  reduced copy, and scanners created from loaded WASM reuse its compiled module.

### Fixed

- An integer overflow in the WebAssembly QR retry on very large images.

### Docs

- [Fast end-to-end scanning](docs/PERFORMANCE.md): input paths, copy costs and
  threading guidance, linked from every binding guide.

## 1.3.0

**Breaking API changes in every binding.** `scan` returns decoded values and
their locations; `inspect` returns the detailed report. Native consumers must
rebuild for ABI 6. See the [migration guide](docs/API_MIGRATION.md).

### Application API

- `scan` returns `values`, `barcodes` (text, format, polygon and rectangle) and
  `best`. `inspect` adds timing, unread regions and diagnostics, replacing the
  `debug` option. The `unfinished` result flag is removed; it was set on nearly
  every scan and gave no useful signal.
- The extended-budget scan option is removed: it did not change results in
  Medium, High or Very High.
- Supplement policies are lowercase like the modes: `"ignore"`, `"read"` and
  `"require"`.
- Per-call formats override the scanner's formats in every binding. Rectangles
  are integers in every binding. Python and JavaScript errors share the same
  `code` names.
- The free `best()` function and direct iteration, indexing and `len` on Python
  and Rust results are removed; use `result.best` and `result.barcodes`.
- JavaScript adds `tapirscan/browser`: scan files, images, video frames, canvases
  and bitmaps in a bundled worker. Construction is synchronous, scans return
  promises, and server rendering is supported. Next.js and Vite production builds
  bundle the worker and WASM; Vite 6/7 development servers need one
  [configuration line](bindings/javascript/README.md#browser-apps-react-and-svelte).
- C, C++ and Java share the scanner, options and result model of the other
  bindings. One native library contains all four effort modes. ABI 6 provides
  caller-owned error details, typed access and on-demand JSON. C scanner options
  have an explicit initializer; C++ rejects temporary image buffers.
- Rust mode features only add modes: all four are default features, and
  smaller builds disable the defaults and list their modes.
- Data Matrix, PDF417, Aztec and MaxiCode report `reader_initialization` as
  false when the symbol has no reader-initialization flag; other formats leave it
  unavailable.
- Java accepts `MemorySegment` pixels without copying. Python wheels bundle the
  native library. Rust barcodes implement serde `Serialize`. JavaScript and
  Python expose typed format identifiers.
- JavaScript adds experimental Turbo presets `2`, `4`, `8` and `16` for faster
  1D scanning, including Retail, in both the core and the browser entry. They may change in minor releases; see
  [Turbo presets](bindings/javascript/README.md#experimental-turbo-presets).

### Scanner behavior

- Linear barcodes are localized by bar-segment voting, and areas grown along the
  bars merge duplicate reads of one label; separate labels with equal values stay
  separate.
- New recovery passes target low contrast, camera shake, defocus and small print
  on retail labels. High and Very High read EAN-8 and UPC-E in the retail scan;
  Very High adds subpixel recovery for small EAN-13 symbols.
- QR Code and Aztec add recovery passes for difficult symbols.
- On the maintainer's development image sets these changes found more barcodes
  with fewer duplicates; they are not a published benchmark.
- Reads, geometry, ordering and latency can differ from 1.2.2. Higher effort
  does not guarantee more reads on every image.

### Known issues

- A linear barcode decoded along a slightly diagonal scanline can get an outline
  tilted by a few degrees, extending a few pixels past the bars at two corners.
  Decoded values are unaffected.

### Packaging

- All implemented linear and 2D formats are supported, with documented
  [variant limitations](docs/FORMATS.md).
- Packages include the complete MIT and Apache 2.0 license texts, correcting the
  license files in the 1.2.2 artifacts.

## 1.2.2 — 2026-09-25

- Public `low` now uses the original Turbo policy across all bindings; higher
  effort modes remain available. Low prioritizes speed and can miss difficult
  symbols; Medium remains the default API mode. The previous Low is
  TS-Low Classic in the demo. Experimental Turbo tiers remain demo-only.
- Demo cards pause without disappearing; More scanners controls visibility.
  Basic ZXing and ZXing-JS readers are separate optional comparisons.

- Speed up Medium, High and Very High recovery crops with pixel-identical integer interpolation and cached rows; retain existing APIs and scan behavior.

- Recover fuller barcode display outlines with bounded profile agreement when strict bar tracing fails, including high-resolution photos.

- Measure high-resolution linear barcode extents with adaptive cross-section spacing and outer-edge priority under the existing sample budget.

- Measure full visible linear-bar extents and reconcile competing interpretations through connected source-bar footprints.

- Reconcile crossing linear reads through distributed source-bar ownership while preserving earlier duplicate proofs.
- Suppress weak ITF interpretations when supported retail reads demonstrably occupy the same bars.

- Follow changing bar widths when consolidating folded linear observations.
- Reuse well-resolved EAN8/UPC-E coverage before enlarged detail rescans, while
  retaining recovery for small or weakly supported symbols.

- Recover additional strongly sheared retail labels with bounded sparse envelope fits.
- Consolidate more warped linear observations using continuous ink and paper evidence,
  while preserving separate equal-value labels and existing work limits.
- Specialize exact RGB/RGBA luminance conversion and borrow packed grayscale inputs
  for additional format readers.

- Preserve unchanged generated package and adapter inputs during refresh; serialize
  supported package builds and provide experimental WASM assets outside release identities.
- Clarify candidate scanning, mode budgets and frame reconciliation; reuse retail
  conversion storage and remove fixed sampling-list heap allocations.
- Support Chromium comparisons and retained public outputs for labeled experiments.

- Make release WASM identities independent of checkout paths.
- Maintain production algorithms directly in `core/src` with explicit effort-mode
  features; originally preserve recipes under `historical/` (subsequently moved
  to the experiment archive).
- Separate profile sampling, decoding, observation association, retry planning and
  physical identity/conflict resolution into concrete stages.
- Assemble native results on typed data, including supplements, ordering and unread
  regions. JSON serialization is limited to outputs and optional diagnostics.

## 1.2.1 — 2026-09-19

- Enable retail formats (EAN13, UPCA, EAN8 and UPCE) by default across all public
  bindings. Explicit EAN13 selection retains its existing reader path.
- Keep Medium effort and ignored supplements as defaults; native ABI 4 is unchanged.

## 1.2.0 — 2026-09-17

**Breaking changes:** this early-library minor release intentionally changes the
application APIs. Existing callers should follow the migration guide below.

- Mark all retail formats (EAN13, UPCA, EAN8 and UPCE) as supported. Formats
  outside the retail group remain experimental.
- Unify JavaScript, Python and standalone Rust around scan results with decoded
  instances, undecoded proposal geometry and truthful work-limit status.
- Replace finish-candidates booleans with a format-independent extended-budget flag
  while retaining the concise `best` selection helper. Align Rust metadata absence and bounds.
- Medium shares primary EAN/UPC profile evidence when EAN8 or UPCE is enabled,
  with bounded short-code recovery. EAN8-only uses the same recovery as retail
  selection. EAN13-only and opt-in supplement policies retain their reader paths.
- See [migration](docs/API_MIGRATION.md) for intentional breaking changes. Native
  ABI 4 is unchanged; shared retail recipes have new immutable tags.
- Rust supports `scan(image)` with defaults and `scan_with_options(image, options)`
  for explicit settings. `best` remains the selection helper across bindings.

## 1.1.0 — 2026-09-17

- Standalone Rust crate with one-shot scanning, reusable scanners, all four runtime
  modes, borrowed raw/image buffers and owned typed results. Packaging reproduces
  pinned engines with no local path dependencies; default EAN-13 results avoid a
  JSON round trip. Cross-language parity covers metadata and undecoded evidence.

- Optional per-scan `finish_candidates` / `finishCandidates` lets selected
  EAN13/UPC-A candidates continue beyond shared frame budgets. Default scanning
  stays bounded; per-candidate effort and other limits still apply.
- Retail decoding shares grayscale/template work and coverage calculations.
  Source-pixel evidence consolidates duplicate linear observations while preserving
  separate products and different supplements.
- The demo supports candidate continuation alongside camera, comparison and
  ground-truth label controls.

- One-shot `scan()` and reusable scanners return all decoded instances with
  immutable results, source-image geometry, support, timing and work-limit status.
- Python accepts Pillow images, NumPy arrays, PyTorch tensors and explicit pixel
  buffers. Float ranges and layouts are explicit; optional BGR input supports OpenCV.
- Format identifiers and presets select EAN/UPC, linear and matrix readers.
  Additional readers are experimental; effort modes control EAN13/UPCA, Common1D
  and QR Code search.
- QR High adds threshold/sharpen recovery; Very High adds bounded curved-grid
  recovery. Common1D improves low-contrast and scanline decoding; strong mixed-format
  reads can avoid redundant deep EAN retries. QR-only packed RGBA uses direct WASM upload.
- Strict Clippy checks cover the base core, selected mode recipes, additional readers
  and native bindings in routine validation.
- Optional `Ignore`, `Read` and `Require` policies control EAN/UPC supplements.
  Supplement text is separate; polygons describe the main barcode.
- Results expose available payload bytes, GS1 and structured-append metadata.
  `.best` selects the highest numeric support, not cross-format confidence.
- Python `as_dict()` provides JSON-compatible public results. Optional diagnostics
  expose typed undecoded regions and reader-specific search evidence.
- JavaScript supports configurable WASM loading, immutable scanner configuration,
  synchronous reusable scans, and browser worker/camera examples.
- Native consumers use ABI 4, with version checks and descriptive errors.
- CI validates supplement association and geometry with a pinned test encoder,
  alongside cross-language and installation checks.

See the [Python](bindings/python/README.md), [JavaScript](bindings/javascript/README.md)
and [native binding](docs/NATIVE_BINDINGS.md) guides for the current API. Publication
steps are in [the release checklist](docs/RELEASING.md).
