# Structured content

Content parsing returns the named fields of structured barcode text: GS1
element strings, web addresses, Wi-Fi settings, contacts, payment slips,
health-industry labels, VINs, postal labels, book numbers and driver's licenses.
It runs on decoded text, and on a barcode's format where the text alone is
ambiguous; it never changes what is scanned. Plain text has no content.

```python
content = barcode.content  # or tapirscan.parse_content(text)
if content and content.kind == "WiFi":
    connect(content.get("ssid"), content.get("password"))
```

| Language   | From a barcode                              | From text                                     |
| ---------- | ------------------------------------------- | --------------------------------------------- |
| Rust       | `barcode.content()`                         | `tapirscan::parse_content(text, gs1)`         |
| Python     | `barcode.content`, `parse_content(barcode)` | `tapirscan.parse_content(text, *, gs1=None)`  |
| JavaScript | `barcode.content`                           | none                                          |
| Java       | `Tapirscan.parseContent(barcode)`           | `Tapirscan.parseContent(text)`, `(text, gs1)` |
| C++        | `tapirscan::parse_content(barcode)`         | `tapirscan::parse_content(text, gs1 = false)` |
| C          | `tapirscan_parse_barcode_content`           | `tapirscan_parse_content` with `gs1` 0 or 1   |
| Swift      | `parseContent(barcode)`, `barcode.content`  | `parseContent(text, gs1: false)`              |
| Android    | `Tapirscan.parseContent(barcode)`           | `Tapirscan.parseContent(text)`, `(text, gs1)` |

Dart and Flutter do not parse content.

Plain text has no content: an empty optional, `None`, `nil`, an absent
`content` field or a 0 handle (see the
[C guide](../bindings/c/README.md#structured-content)); Swift calls throw native
errors. Where `gs1` is optional, text is parsed without GS1 and a barcode with
its own flag; Python's `gs1` overrides the flag when given.

A `Content` has a `kind` and `fields` in payload order. Each field is a
`name`/`value` pair; a name repeats when the payload repeats it, such as a
contact's phone numbers. `get(name)` returns the first value (`content[name]` in
Swift), `get_all(name)` every value (`getAll` in Java and Android, `all` in
Swift). Values are
unescaped but otherwise as encoded: dates, amounts and coordinates stay text.

GS1 element strings carry no visible marker, so they are parsed only when the
reader reported GS1 or you pass `gs1 = true`.

### Variants of a symbology

Many named barcodes are an existing symbology with a fixed payload: ITF-14,
Leitcode and Identcode are ITF; LOGMARS and VIN labels are Code 39; SSCC-18
(NVE) and EAN-14 are GS1-128. They are read by that symbology and told apart by
content, not by format bits, like Code 32 and PZN. A separate bit would read
the same bars twice and make every selection pay for the check.

Where the digits are ambiguous alone, the barcode overloads use its format: an
ITF with 14 digits is a GTIN-14 (`GS1`, element `01`) when its GS1 check digit
holds, else a `Leitcode` when its Deutsche Post check digit holds; 12 ITF digits
with that check are an `Identcode`. Text alone never yields these three.

| Variant                    | Read as                 | Content                                     |
| -------------------------- | ----------------------- | ------------------------------------------- |
| ITF-14                     | `ITF`                   | `GS1` with `01` (barcode overloads)         |
| Leitcode, Identcode        | `ITF`                   | `Leitcode`, `Identcode` (barcode overloads) |
| SSCC-18 / NVE-18, EAN-14   | `Code128` with GS1      | `GS1` with `00` or `01`                     |
| LOGMARS                    | `Code39`                | none: a print specification                 |
| VIN                        | `Code39`, `DataMatrix`  | `VIN`                                       |
| HIBC                       | `Code39`, `Code128`, 2D | `HIBC`                                      |
| UPU S10                    | `Code128`               | `UPUS10`                                    |
| DPD                        | `Code128`               | `DPD`                                       |
| UPN QR                     | `QRCode`                | `UPNQR`                                     |
| Mailmark 2D                | `DataMatrix`            | `Mailmark2D`                                |
| DataBar Truncated, Stacked | `DataBar`               | `GS1`                                       |

## JSON

Wherever a barcode is exported as JSON, `content` sits beside its other fields:
Rust serde, the JSON of a C scan result, Python `as_dict()` and the JavaScript
barcode. The C++ and Java accessors read that JSON only for inspection
diagnostics, so they expose no `content` field; use `parse_content`. It has the
same shape everywhere it appears:

```json
{ "kind": "WiFi", "fields": [{ "name": "ssid", "value": "Cafe" }] }
```

Plain text has no `content` member (Python `as_dict()` has `None`, like its other
unavailable metadata). Native typed results parse the text when the JSON is
produced, so their scans do not pay for it. JavaScript and Python barcodes carry
`content` from the scan, which costs a few microseconds per decoded barcode.
Inspection reports are unstable engine diagnostics and carry no `content`.

## Kinds

Kinds marked _experimental_ may change their fields or recognition, or be
removed, in minor releases. The other kinds and their field names are stable.

| Kind                         | Recognized by                                                      |
| ---------------------------- | ------------------------------------------------------------------ |
| `GS1`                        | GS1 flag; `]C1`, `]d2`, `]Q3`, `]e0`, `]J1`; `(01)…`; Digital Link |
| `URL`                        | `http://`, `https://`, `www.` with a host name; `URLTO:`, `MEBKM:` |
| `Email`                      | `mailto:`, `MATMSG:`, `SMTP:`; text that is one e-mail address     |
| `Phone`                      | `tel:`                                                             |
| `SMS`                        | `SMSTO:`, `MMSTO:`, `sms:`, `mms:`                                 |
| `Geo`                        | `geo:`                                                             |
| `WiFi`                       | `WIFI:`                                                            |
| `Contact`                    | vCard, `MECARD:`, `BIZCARD:`                                       |
| `Calendar`                   | iCalendar `VEVENT`                                                 |
| `ISBN`                       | 978 and 979 (not 979-0) EAN-13 digits, `ISBN …`, `urn:isbn:`       |
| `SwissQRBill` (experimental) | `SPC` with an `EPD` trailer                                        |
| `EPCPayment` (experimental)  | SEPA credit transfer, `BCD`                                        |
| `HIBC` (experimental)        | `+` and a valid mod-43 check character                             |
| `VIN` (experimental)         | 17 characters with a valid check digit                             |
| `AAMVA` (experimental)       | `@` and an `ANSI ` or `AAMVA` header                               |
| `Leitcode` (experimental)    | ITF barcode, 14 digits, Deutsche Post check digit                  |
| `Identcode` (experimental)   | ITF barcode, 12 digits, Deutsche Post check digit                  |
| `UPUS10` (experimental)      | 2 letters, 8 digits, check digit, 2-letter country                 |
| `DPD` (experimental)         | `%` and 27 characters ending in 6 digits                           |
| `UPNQR` (experimental)       | `UPNQR` with a valid recipient IBAN                                |
| `Mailmark2D` (experimental)  | `JGB ` and the Mailmark 2D item data                               |

Without a scheme, only `www.` addresses are URLs: names such as `example.com`
cannot be told apart from ordinary text, so they stay plain. The `URL` field of a
`MEBKM:` bookmark is the exception: it may name such a host without a scheme.

## Fields

- **GS1:** one field per element, named by its application identifier (`01`,
  `17`, `10`, `3103`, …). Every form applies the same element rules:
  fixed-length values have exactly their length and identification keys (GTIN,
  SSCC, GLN, …) a valid check digit, so an invalid element makes the text plain
  (or a URL). Digital Link URLs add `url` and report a GTIN-8, -12 or -13 key
  as 14 digits.
- **URL:** `url` as encoded (a `www.` address has no scheme), and `title` for
  bookmarks. **Phone:** `number`.
- **Email:** `to` (repeated), `cc`, `bcc`, `subject`, `body`.
- **SMS:** `number` (repeated), `subject`, `message`.
- **Geo:** `latitude`, `longitude`, `altitude`, `query`.
- **WiFi:** `ssid`, `security` (`WPA`, `WEP`, `nopass`, …), `password`, `hidden`,
  and for enterprise networks `eapMethod`, `phase2Method`, `anonymousIdentity`,
  `identity`.
- **Contact:** `name`, `organization`, `title`, `phone`, `email`, `address`,
  `url`, `note`, `birthday`, `nickname`.
- **Calendar:** `summary`, `start`, `end`, `duration`, `location`,
  `description`, `organizer`, `url`.
- **SwissQRBill:** `iban`, `creditorName`, `creditorAddress`,
  `creditorCountry`, `amount`, `currency`, the same three `debtor…` fields,
  `referenceType`, `reference`, `message`, `billingInformation`,
  `alternativeScheme`.
- **EPCPayment:** `bic`, `name`, `iban`, `currency`, `amount`, `purpose`,
  `reference`, `text`, `information`.
- **HIBC:** `labelerId`, `productId`, `unitOfMeasure`; secondary data
  `quantity`, `expiry`, `lot` or `serial`; `link` on a separate secondary symbol.
- **VIN:** `vin`, `wmi`, `vds`, `vis`, `modelYear`, `plant`, `serial`. An `I`
  prefix on Code 39 labels is removed.
- **AAMVA:** `issuerId`, `version`, `documentType` (`DL`, `ID`),
  `licenseNumber`, `lastName`, `firstName`, `middleName`, `fullName`,
  `dateOfBirth`, `expirationDate`, `issueDate`, `sex`, `street`, `street2`,
  `city`, `state`, `postalCode`, `country`, `height`, `eyeColor`, `hairColor`,
  `vehicleClass`, `restrictions`, `endorsements`, `documentDiscriminator`,
  `complianceType`. Dates keep the issuer's order (`MMDDCCYY` in the US,
  `CCYYMMDD` in Canada).
- **ISBN:** `isbn13`, and `isbn10` for numbers starting with 978. A book's price
  is not in the number; many books print it in a five-digit supplement, by a
  convention that varies by country. Read it as `eanAddOn` with the
  `eanAddOnPolicy` `read`.
- **Leitcode:** `postcode`, `street`, `houseNumber`, `product`.
  **Identcode:** `center`, `customer`, `delivery`.
- **UPUS10:** `serviceIndicator`, `serial`, `check`, `country`.
- **DPD:** `postcode`, `parcelNumber`, `service`, `country`.
- **UPNQR:** `payerIban`, `deposit`, `withdrawal`, `payerReference`,
  `payerName`, `payerStreet`, `payerCity`, `amount`, `paymentDate`, `urgent`,
  `purposeCode`, `purpose`, `dueDate`, `iban`, `reference`, `name`, `street`,
  `city`.
- **Mailmark2D:** `informationType`, `version`, `class`, `supplyChain`, `item`,
  `destination`, `returnToSender`, `returnPostcode`, `customerContent`.

## Validation

A payload that fails these checks has no content, rather than partial fields:

- **GS1:** known application identifiers, fixed-length elements of the right
  length, and GTIN/SSCC/GLN check digits.
- **Payments:** the IBAN checksum; Swiss QR-bills also need a Swiss or
  Liechtenstein IBAN and all mandatory lines.
- **HIBC:** the check character. **VIN:** the position-9 check digit, so VINs
  without one (common in Europe) are not recognized.
- **AAMVA:** a license number or last name.
- **Leitcode, Identcode:** the Deutsche Post check digit (weights 4 and 9).
  **UPUS10:** the mod-11 check digit. **UPNQR:** the recipient IBAN.
- **DPD, Mailmark2D:** nothing but the layout; DPD labels carry no check digit
  in the barcode text. The two country letters of a `UPUS10` item are not
  looked up in ISO 3166.
- **URL:** a host after `http://` or `https://`, and no whitespace in the
  address.
- **ISBN:** the check digit. A 10-digit ISBN needs the `ISBN` or `urn:isbn:`
  label, a label that names the length (`ISBN-13:`, `ISBN10:`) needs that many
  digits, and 979-0 numbers are printed music (ISMN), not books.

Not covered: Aadhaar QR codes, GS1 element titles and value conversion, Swiss
QR-bill alternative-scheme payloads, and vCard parameters such as `TYPE=WORK`.
