// QR payload builders: the text of a Wi-Fi login, contact, email, EPC payment,
// Swiss QR bill and so on, to pass as the data of a QRCode. The formats are
// written (validated and escaped) by the writer module; this file only types
// the fields and sends them across the boundary (hex-encoded UTF-8 values).

import { WriteError } from "./write.js";

/** Bytes of a request in, text out: the writer's `op=payload` call. */
export type PayloadRunner = (lines: string[]) => string;

/** A number given as a number or as the exact text (amounts keep their trailing zeros). */
type Decimal = number | string;

/** Wi-Fi network login (`WIFI:T:WPA;S:name;P:password;;`). */
export interface WifiPayload {
  /** Network name, at most 32 bytes. */
  ssid: string;
  /**
   * WPA: 8 to 63 bytes of UTF-8 or 64 hex digits; SAE: 1 to 128 bytes of UTF-8; WEP: 5 or 13
   * ASCII characters or 10 or 26 hex digits. A name or password of only hex digits is written in
   * quotes (the ZXing convention; not verified on real Android or iOS devices).
   */
  password?: string;
  /** Default `"WPA"` with a password, `"nopass"` without. */
  security?: "WPA" | "WEP" | "SAE" | "nopass";
  /** The network does not broadcast its name. */
  hidden?: boolean;
}

export type PhoneType =
  | "HOME"
  | "WORK"
  | "CELL"
  | "FAX"
  | "VOICE"
  | "PAGER"
  | "MSG"
  | "VIDEO"
  | "CAR"
  | "ISDN"
  | "MODEM"
  | "BBS"
  | "PCS"
  | "PREF";
export type EmailType = "INTERNET" | "HOME" | "WORK" | "PREF" | "X400";
export type AddressType = "DOM" | "INTL" | "POSTAL" | "PARCEL" | "HOME" | "WORK" | "PREF";

/** A phone number or email address, with vCard types. */
export interface Typed<T extends string> {
  value: string;
  /** vCard TYPE parameters, e.g. `["WORK", "CELL"]`. */
  type?: T | T[];
}

export interface PostalAddress {
  street?: string;
  city?: string;
  region?: string;
  postalCode?: string;
  country?: string;
}

/** Fields both contact formats carry. */
export interface MecardPayload {
  firstName?: string;
  lastName?: string;
  nickname?: string;
  organization?: string;
  title?: string;
  /** Phone numbers: digits and `+-.()/*# ` only. */
  phones?: string[];
  emails?: string[];
  urls?: string[];
  address?: PostalAddress;
  note?: string;
  /** `YYYY-MM-DD`. */
  birthday?: string;
}

/** vCard 3.0: the MECARD fields plus name parts, types and a display name. */
export interface VcardPayload extends Omit<MecardPayload, "phones" | "emails" | "address"> {
  middleName?: string;
  prefix?: string;
  suffix?: string;
  /** Display name (`FN`); derived from the name parts or the organization when absent. */
  fullName?: string;
  phones?: (string | Typed<PhoneType>)[];
  emails?: (string | Typed<EmailType>)[];
  address?: PostalAddress & { type?: AddressType | AddressType[] };
}

export interface MailtoPayload {
  /** One or more recipients. */
  to: string | string[];
  cc?: string | string[];
  bcc?: string | string[];
  subject?: string;
  /** Line breaks are written as `%0D%0A`. */
  body?: string;
}

/** The Japanese `MATMSG:` email format. */
export interface MatmsgPayload {
  to: string;
  subject?: string;
  body?: string;
}

export interface SmsPayload {
  /** One number; several only with `format: "sms"`. */
  number: string | string[];
  message?: string;
  /** `"smsto"` (default) or RFC 5724 `"sms"`. */
  format?: "smsto" | "sms";
}

export interface GeoPayload {
  /** Degrees, -90 to 90, a plain decimal. */
  latitude: Decimal;
  /** Degrees, -180 to 180. */
  longitude: Decimal;
  /** Metres. */
  altitude?: Decimal;
  /** A label the map app shows. */
  query?: string;
}

/**
 * A calendar event. Dates are `YYYY-MM-DD` (all day), `YYYY-MM-DDTHH:MM[:SS]Z`
 * (UTC) or the same without `Z` (floating local time); `end` must be after
 * `start` and of the same kind.
 */
export interface EventPayload {
  summary: string;
  start: string;
  /** For whole days, the day after the last one. */
  end?: string;
  /** ISO 8601 duration such as `PT1H30M`; not with `end`. */
  duration?: string;
  location?: string;
  description?: string;
  /** An email address. */
  organizer?: string;
  url?: string;
  uid?: string;
  /** The `DTSTAMP`, written only when given. */
  timestamp?: string;
}

/** EPC069-12 SEPA credit transfer (Girocode). Use with variant `"EPCQR"`. */
export interface EpcPayload {
  /** Beneficiary, at most 70 characters. */
  name: string;
  /** Checked (mod 97). */
  iban: string;
  /** 8 or 11 characters; optional. */
  bic?: string;
  /** Euros, 0.01 to 999999999.99. */
  amount?: Decimal;
  /** Four-letter ISO 20022 purpose code. */
  purpose?: string;
  /** Structured reference (an ISO 11649 `RF` reference is checked); not with `text`. */
  reference?: string;
  /** Unstructured remittance, at most 140 characters. */
  text?: string;
  /** Beneficiary to originator, at most 70 characters. */
  information?: string;
}

/**
 * A Swiss QR bill party: structured (type `S`) or combined (type `K`) address. Guidelines v2.4
 * removed type `K`; it is still accepted to reproduce existing bills, but a bank may reject it.
 */
export interface SwissParty {
  name: string;
  street?: string;
  buildingNumber?: string;
  postalCode?: string;
  town?: string;
  /** Combined address line 1 (type `K`): street and number. */
  line1?: string;
  /** Combined address line 2 (type `K`): postal code and town. */
  line2?: string;
  /** Two-letter country code. */
  country: string;
}

/** Swiss QR bill (SPC 0200). Use with variant `"SwissQR"`. */
export interface SwissQrPayload {
  /** Swiss or Liechtenstein IBAN; a QR-IBAN with `reference_type` QRR. */
  iban: string;
  creditor: SwissParty;
  /** Optional: all of it or none. */
  debtor?: SwissParty;
  /**
   * 0.01 to 999999999.99 without leading zeros; omit when the payer chooses it. `0.00` is only
   * for the "DO NOT USE FOR PAYMENT" notice (guidelines 4.4), which is not checked here.
   */
  amount?: Decimal;
  /** Required: `"CHF"` or `"EUR"`; a QR-IBAN and the QR reference are for CHF only. */
  currency: "CHF" | "EUR";
  /** Derived from `reference` when absent. */
  referenceType?: "QRR" | "SCOR" | "NON";
  /** QRR: 27 digits with the check digit; SCOR: ISO 11649. Spaces are allowed. */
  reference?: string;
  message?: string;
  /** Starts with `//`. */
  billingInformation?: string;
  /** At most two. */
  alternativeScheme?: string | string[];
}

/**
 * UPN QR, the Slovenian payment order (layout and control sum from the ZBS technical standard; no
 * byte-exact specimen of a whole payload was available to test against). Names, addresses and the
 * purpose may not start or end with a space. Use with variant `"UPNQR"`.
 */
export interface UpnQrPayload {
  payerIban?: string;
  deposit?: boolean;
  withdrawal?: boolean;
  /** Model and number together, no spaces. */
  payerReference?: string;
  payerName?: string;
  payerStreet?: string;
  payerTown?: string;
  /** Euros; omit when the payer fills it in. */
  amount?: Decimal;
  /** `DD.MM.YYYY`. */
  paymentDate?: string;
  urgent?: boolean;
  /** Four upper-case letters. */
  purposeCode?: string;
  purpose?: string;
  /** `DD.MM.YYYY`. */
  dueDate?: string;
  /** The recipient's IBAN. */
  iban: string;
  /** Model and number together, at most 26 characters, no spaces: `SI121234-5-67890`. */
  reference?: string;
  creditorName: string;
  creditorStreet?: string;
  creditorTown: string;
}

/**
 * Builders of QR payload text. Each returns the string to pass as the data of
 * a `QRCode`; a value the format cannot carry throws a `WriteError`
 * (`invalid_data`, or `invalid_option` for a field or name that does not
 * exist), never a silently changed payload.
 */
export interface PayloadBuilders {
  /** A web address or other URI (checked, not changed). */
  url(url: string): string;
  wifi(options: WifiPayload): string;
  /** vCard 3.0, lines ending CRLF. */
  vcard(options: VcardPayload): string;
  /** MECARD, the compact Japanese contact format. */
  mecard(options: MecardPayload): string;
  /** `mailto:` (RFC 6068). */
  mailto(options: MailtoPayload): string;
  matmsg(options: MatmsgPayload): string;
  /** `tel:` and a number of digits and `+-.()/*# `. */
  tel(number: string): string;
  sms(options: SmsPayload): string;
  /** `geo:` (RFC 5870). */
  geo(options: GeoPayload): string;
  /** A `VEVENT` in a `VCALENDAR` (RFC 5545), lines ending CRLF. */
  event(options: EventPayload): string;
  /** Girocode; encode with `variant: "EPCQR"`. */
  epc(options: EpcPayload): string;
  /** Swiss QR bill; encode with `variant: "SwissQR"` (and `swissCross: true` to draw the cross). */
  swissQr(options: SwissQrPayload): string;
  /** UPN QR; encode with `variant: "UPNQR"`. */
  upnQr(options: UpnQrPayload): string;
}

const encoder = new TextEncoder();

const snake = (key: string) => key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);

/** The UTF-8 bytes of `value` as hex; a lone surrogate is an error, not U+FFFD. */
function hex(name: string, value: string): string {
  for (let i = 0; i < value.length; i++) {
    const c = value.charCodeAt(i);
    if (
      c >= 0xd800 &&
      c <= 0xdbff &&
      value.charCodeAt(i + 1) >= 0xdc00 &&
      value.charCodeAt(i + 1) <= 0xdfff
    ) {
      i++;
    } else if (c >= 0xd800 && c <= 0xdfff) {
      throw new WriteError(
        "invalid_data",
        `\`${name}\` has a lone surrogate (U+${c.toString(16).toUpperCase()}), which is not text`,
      );
    }
  }
  let out = "";
  for (const b of encoder.encode(value)) out += b.toString(16).padStart(2, "0");
  return out;
}

type Entry = [string, string];

/** Fields that take a number; every other text field must be a string. */
const NUMBERS = ["amount", "latitude", "longitude", "altitude"];
/** Fields that take a boolean. */
const FLAGS = ["hidden", "deposit", "withdrawal", "urgent"];
/** The only fields that repeat (an array of values); an array anywhere else is a mistake. */
const LISTS = ["to", "cc", "bcc", "number", "alternative_scheme"];

/**
 * A finite number as plain decimal text, never an exponent (`1e-7` is `0.0000001`); `-0` is `0`.
 * The Python binding writes the same text for the same number.
 */
function plainNumber(n: number): string {
  if (n === 0) return "0";
  const s = String(n);
  const m = /^(-?)(\d+)(?:\.(\d+))?e([+-]\d+)$/.exec(s);
  if (m === null) return s;
  const [, sign = "", whole = "", fraction = "", exponent = "0"] = m;
  const digits = whole + fraction;
  const point = whole.length + Number(exponent);
  if (point <= 0) return `${sign}0.${"0".repeat(-point)}${digits}`;
  if (point >= digits.length) return `${sign}${digits}${"0".repeat(point - digits.length)}`;
  return `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
}

function scalar(name: string, value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" && Number.isFinite(value) && NUMBERS.some((n) => name.endsWith(n)))
    return plainNumber(value);
  if (typeof value === "boolean" && FLAGS.includes(name)) return value ? "true" : "false";
  throw new WriteError("invalid_option", `\`${name}\` has the wrong type: ${String(value)}`);
}

/** `options` must be a plain object (not null, an array or a primitive). */
function plainObject(options: unknown): asserts options is object {
  if (typeof options !== "object" || options === null || Array.isArray(options))
    throw new WriteError("invalid_option", "payload options must be an object");
}

/** A list option: an array of strings; a bare string would be read letter by letter. */
function list<T>(name: string, value: readonly T[] | undefined): readonly T[] {
  if (value === undefined) return [];
  if (!Array.isArray(value)) throw new WriteError("invalid_option", `\`${name}\` must be an array`);
  return value as readonly T[];
}

/** The fields of `options`: arrays repeat the key, `undefined` is absent, unknown keys throw. */
function entries(
  options: object,
  allowed: readonly string[],
  prefix = "",
  into: Entry[] = [],
): Entry[] {
  plainObject(options);
  for (const [key, value] of Object.entries(options)) {
    if (value === undefined) continue;
    if (!allowed.includes(key))
      throw new WriteError(
        "invalid_option",
        `unknown payload option: ${prefix === "" ? "" : `${prefix}.`}${key}`,
      );
    const name = `${prefix === "" ? "" : `${prefix}_`}${snake(key)}`;
    if (Array.isArray(value) && !LISTS.includes(name))
      throw new WriteError("invalid_option", `\`${name}\` takes one value, not an array`);
    for (const item of Array.isArray(value) ? (value as unknown[]) : [value])
      into.push([name, scalar(name, item)]);
  }
  return into;
}

function nested(
  into: Entry[],
  name: string,
  value: object | undefined,
  allowed: readonly string[],
): void {
  if (value !== undefined) entries(value, allowed, name, into);
}

/** vCard TYPE parameters: one string or an array of strings, joined by commas. */
function typeParam(name: string, type: unknown): string {
  if (type === undefined) return "";
  const items: unknown[] = Array.isArray(type) ? type : [type];
  for (const t of items)
    if (typeof t !== "string")
      throw new WriteError("invalid_option", `\`${name}\` has the wrong type: ${String(t)}`);
  return (items as string[]).join(",");
}

/** A list of plain values or typed ones: `phone` and parallel `phone_type`. */
function typedList(
  into: Entry[],
  name: string,
  items: readonly (string | Typed<string>)[] | undefined,
): void {
  let typed = false;
  const types: string[] = [];
  for (const item of list(`${name}s`, items)) {
    const o: Typed<string> = typeof item === "string" ? { value: item } : item;
    plainObject(o);
    for (const [key, v] of Object.entries(o))
      if (v !== undefined && key !== "value" && key !== "type")
        throw new WriteError("invalid_option", `unknown payload option: ${key}`);
    into.push([name, scalar(name, o.value)]);
    const type = typeParam(`${name}_type`, o.type);
    typed ||= type !== "";
    types.push(type);
  }
  if (typed) for (const t of types) into.push([`${name}_type`, t]);
}

const MECARD_KEYS = [
  "firstName",
  "lastName",
  "nickname",
  "organization",
  "title",
  "phones",
  "emails",
  "urls",
  "address",
  "note",
  "birthday",
] as const;
const VCARD_KEYS = [...MECARD_KEYS, "middleName", "prefix", "suffix", "fullName"] as const;
const ADDRESS_KEYS = ["street", "city", "region", "postalCode", "country"] as const;
const PARTY_KEYS = [
  "name",
  "street",
  "buildingNumber",
  "postalCode",
  "town",
  "line1",
  "line2",
  "country",
] as const;

/** Contact fields: the list-valued ones are plural in the API and singular in the writer. */
function contact(options: VcardPayload | MecardPayload, vcard: boolean): Entry[] {
  plainObject(options);
  const allowed: readonly string[] = vcard ? VCARD_KEYS : MECARD_KEYS;
  const { phones, emails, urls, address, ...plain } = options as VcardPayload;
  const into = entries(plain, allowed);
  if (vcard) {
    typedList(into, "phone", phones);
    typedList(into, "email", emails);
    if (address !== undefined) {
      plainObject(address);
      const { type, ...rest } = address;
      nested(into, "", rest, ADDRESS_KEYS);
      if (type !== undefined) into.push(["address_type", typeParam("address_type", type)]);
    }
  } else {
    for (const [name, list_] of [
      ["phone", phones],
      ["email", emails],
    ] as const)
      for (const v of list(`${name}s`, list_ as string[] | undefined))
        into.push([name, scalar(name, v)]);
    nested(into, "", address, ADDRESS_KEYS);
  }
  for (const v of list("urls", urls)) into.push(["url", scalar("url", v)]);
  return into;
}

const WIFI = ["ssid", "password", "security", "hidden"];
const MAILTO = ["to", "cc", "bcc", "subject", "body"];
const MATMSG = ["to", "subject", "body"];
const SMS = ["number", "message", "format"];
const GEO = ["latitude", "longitude", "altitude", "query"];
const EVENT = [
  "summary",
  "start",
  "end",
  "duration",
  "location",
  "description",
  "organizer",
  "url",
  "uid",
  "timestamp",
];
const EPC = ["name", "iban", "bic", "amount", "purpose", "reference", "text", "information"];
const SWISS = [
  "iban",
  "creditor",
  "debtor",
  "amount",
  "currency",
  "referenceType",
  "reference",
  "message",
  "billingInformation",
  "alternativeScheme",
];
const UPN = [
  "payerIban",
  "deposit",
  "withdrawal",
  "payerReference",
  "payerName",
  "payerStreet",
  "payerTown",
  "amount",
  "paymentDate",
  "urgent",
  "purposeCode",
  "purpose",
  "dueDate",
  "iban",
  "reference",
  "creditorName",
  "creditorStreet",
  "creditorTown",
];

/** The builders, running each request through `run`. */
export function payloadBuilders(run: PayloadRunner): PayloadBuilders {
  const build = (kind: string, fields: Entry[]) =>
    run(["op=payload", `kind=${kind}`, ...fields.map(([k, v]) => `field.${k}=${hex(k, v)}`)]);
  const simple = (kind: string, allowed: readonly string[]) => (options: object) =>
    build(kind, entries(options, allowed));
  return {
    url: (url) => build("url", [["url", scalar("url", url)]]),
    wifi: simple("wifi", WIFI),
    vcard: (o) => build("vcard", contact(o, true)),
    mecard: (o) => build("mecard", contact(o, false)),
    mailto: simple("mailto", MAILTO),
    matmsg: simple("matmsg", MATMSG),
    tel: (number) => build("tel", [["number", scalar("number", number)]]),
    sms: simple("sms", SMS),
    geo: simple("geo", GEO),
    event: simple("event", EVENT),
    epc: simple("epc", EPC),
    swissQr(options) {
      plainObject(options);
      const { creditor, debtor, ...plain } = options;
      const into = entries(plain, SWISS);
      nested(into, "creditor", creditor, PARTY_KEYS);
      nested(into, "debtor", debtor, PARTY_KEYS);
      for (const [party, who] of [
        ["creditor", creditor],
        ["debtor", debtor],
      ] as const)
        if (who?.line1 !== undefined || who?.line2 !== undefined)
          into.push([`${party}_address_type`, "K"]);
      return build("swiss_qr", into);
    },
    upnQr: simple("upn_qr", UPN),
  };
}
