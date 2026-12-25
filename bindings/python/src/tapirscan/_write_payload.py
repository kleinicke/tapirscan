"""QR payload builders: the text of a Wi-Fi login, contact, email, payment and so on.

Each function returns the string to pass as the data of a ``"QRCode"``. The
formats are validated and escaped by the native writer; a value a format cannot
carry raises `WriteError` (``invalid_data``, or ``invalid_option`` for an unknown
field or a value of the wrong type) and is never silently changed.

>>> from tapirscan.write import payload, svg
>>> svg("QRCode", payload.wifi(ssid="Cafe", password="correct horse"))  # doctest: +SKIP
"""

from __future__ import annotations

from collections.abc import Mapping as _Mapping
from decimal import Decimal, InvalidOperation
from numbers import Real
from typing import TYPE_CHECKING, Literal, NoReturn, TypedDict, cast

if TYPE_CHECKING:
    from collections.abc import Iterable, Mapping, Sequence

    from typing_extensions import NotRequired

    from ._write_registry import WriteErrorCode

Number = int | float | Decimal | str
"""A number given as a number or as the exact text (amounts keep trailing zeros)."""
PhoneType = Literal[
    "HOME", "WORK", "CELL", "FAX", "VOICE", "PAGER", "MSG", "VIDEO", "CAR", "ISDN",
    "MODEM", "BBS", "PCS", "PREF",
]  # fmt: skip
EmailType = Literal["INTERNET", "HOME", "WORK", "PREF", "X400"]
AddressType = Literal["DOM", "INTL", "POSTAL", "PARCEL", "HOME", "WORK", "PREF"]


class Typed(TypedDict):
    """A vCard phone number or email address with TYPE parameters."""

    value: str
    """The phone number or email address."""
    type: NotRequired[str | Sequence[str]]
    """TYPE parameter or parameters."""


class PostalAddress(TypedDict, total=False):
    """A contact's postal address; vCard also takes ``type``."""

    street: str
    """Street."""
    city: str
    """City."""
    region: str
    """Region."""
    postal_code: str
    """Postal code."""
    country: str
    """Country."""
    type: AddressType | Sequence[AddressType]
    """vCard TYPE parameter or parameters."""


class SwissParty(TypedDict, total=False):
    """A Swiss QR bill party: structured fields or combined ``line1``, ``line2``."""

    name: str
    """Name of the party."""
    street: str
    """Street."""
    building_number: str
    """Building number."""
    postal_code: str
    """Postal code."""
    town: str
    """Town."""
    line1: str
    """Combined address line 1, instead of the structured fields."""
    line2: str
    """Combined address line 2, instead of the structured fields."""
    country: str
    """Country."""


_ADDRESS_KEYS = ("street", "city", "region", "postal_code", "country")
_PARTY_KEYS = (
    "name",
    "street",
    "building_number",
    "postal_code",
    "town",
    "line1",
    "line2",
    "country",
)
_NUMBERS = ("amount", "latitude", "longitude", "altitude")
_FLAGS = ("hidden", "deposit", "withdrawal", "urgent")
_LISTS = ("to", "cc", "bcc", "number", "alternative_scheme")
"""The fields that take several values; a list anywhere else is a mistake."""

Entry = tuple[str, str]


def _fail(code: str, message: str) -> NoReturn:
    from .write import WriteError  # noqa: PLC0415 - write.py imports this module

    raise WriteError(cast("WriteErrorCode", code), message)


def _scalar(name: str, value: object) -> str:
    if isinstance(value, str):
        return value
    if name.endswith(_NUMBERS) and isinstance(value, (Real, Decimal)):
        return _number(name, value)
    if isinstance(value, bool) and name in _FLAGS:
        return "true" if value else "false"
    _fail("invalid_option", f"`{name}` has the wrong type: {value!r}")


def _number(name: str, value: object) -> str:
    """Write a number as plain decimal text, never an exponent.

    Other kinds are a wrong type.

    The JavaScript binding writes the same text for the same number: a float has no
    trailing zeros (``5.0`` is ``5``, like JavaScript's ``5``), ``-0`` is ``0``, a
    ``Decimal`` keeps its digits (``Decimal("2.50")`` is ``2.50``).
    """
    try:
        number = Decimal(str(value))
    except (InvalidOperation, ValueError):  # e.g. Fraction(1, 3) is "1/3"
        number = None
    if isinstance(value, bool) or number is None or not number.is_finite():
        _fail("invalid_option", f"`{name}` has the wrong type: {value!r}")
    if number.is_zero():
        number = abs(number)  # no negative zero
    text = format(number, "f")
    if isinstance(value, float) and "." in text:
        text = text.rstrip("0").rstrip(".")
    return text


def _add(into: list[Entry], name: str, value: object) -> None:
    """One field; ``None`` leaves it out. A list repeats it where that is allowed."""
    if value is None:
        return
    if isinstance(value, (list, tuple)):
        if name not in _LISTS:
            _fail("invalid_option", f"`{name}` takes one value, not a list")
        into.extend((name, _scalar(name, item)) for item in value)
    else:
        into.append((name, _scalar(name, value)))


def _many(into: list[Entry], name: str, value: object) -> None:
    """Add a repeated field given as a list or tuple; a bare string is a mistake."""
    if value is None:
        return
    if not isinstance(value, (list, tuple)):
        _fail("invalid_option", f"`{name}` must be a list, not {value!r}")
    into.extend((name, _scalar(name, item)) for item in value)


def _mapping(name: str, value: object) -> _Mapping[str, object]:
    if not isinstance(value, _Mapping):
        _fail("invalid_option", f"`{name}` must be a mapping, not {value!r}")
    return cast("_Mapping[str, object]", value)


def _fields(
    options: Mapping[str, object], *, skip: Iterable[str] = (), prefix: str = ""
) -> list[Entry]:
    into: list[Entry] = []
    for key, value in options.items():
        if key not in skip:
            _add(into, prefix + key, value)
    return into


def _nested(
    into: list[Entry],
    prefix: str,
    value: Mapping[str, object] | None,
    keys: Sequence[str],
) -> None:
    if value is None:
        return
    value = _mapping(prefix.rstrip("_") or "address", value)
    for key in value:
        if key not in keys:
            _fail("invalid_option", f"unknown field: {prefix}{key}")
    into.extend(_fields(value, prefix=prefix))


def _types(name: str, kinds: object) -> str:
    """Join vCard TYPE parameters, given as text or a list of text, by commas."""
    items = kinds if isinstance(kinds, (list, tuple)) else [kinds]
    for item in cast("Sequence[object]", items):
        if not isinstance(item, str):
            _fail("invalid_option", f"`{name}` has the wrong type: {item!r}")
    return ",".join(cast("Sequence[str]", items))


def _typed(into: list[Entry], name: str, items: Sequence[str | Typed] | None) -> None:
    if items is None:
        return
    if not isinstance(items, (list, tuple)):
        _fail("invalid_option", f"`{name}s` must be a list, not {items!r}")
    types: list[str] = []
    for item in items:
        entry = {"value": item} if isinstance(item, str) else _mapping(name, item)
        extra = set(entry) - {"value", "type"}
        if extra:
            _fail("invalid_option", f"unknown field: {name}.{min(extra)}")
        if entry.get("value") is None:
            _fail("invalid_option", f"`{name}` has the wrong type: None")
        _add(into, name, entry["value"])
        kinds = entry.get("type")
        types.append("" if kinds is None else _types(f"{name}_type", kinds))
    if any(types):
        into.extend((f"{name}_type", t) for t in types)


def _hex(name: str, value: str) -> str:
    try:
        return value.encode().hex()
    except UnicodeEncodeError:  # a lone surrogate is not text
        _fail("invalid_data", f"`{name}` has a lone surrogate, which is not text")


def _run_payload(kind: str, fields: list[Entry]) -> str:
    from .write import _run  # noqa: PLC0415 - write.py imports this module

    lines = ["op=payload", f"kind={kind}"]
    lines.extend(f"field.{k}={_hex(k, v)}" for k, v in fields)
    return _run(lines)[1].decode()


def _check(options: Mapping[str, object], allowed: Sequence[str]) -> None:
    for key in options:
        if key not in allowed:
            _fail("invalid_option", f"unknown payload option: {key}")


def url(url: str) -> str:
    """Return a web address or other URI after checking it."""
    return _run_payload("url", [("url", _scalar("url", url))])


def wifi(
    *,
    ssid: str,
    password: str | None = None,
    security: Literal["WPA", "WEP", "SAE", "nopass"] | None = None,
    hidden: bool | None = None,
) -> str:
    """Wi-Fi login (``WIFI:T:WPA;S:name;P:password;;``).

    ``security`` defaults to ``"WPA"`` with a password and ``"nopass"`` without.
    A WPA password is 8 to 63 bytes of UTF-8 (or 64 hex digits), a SAE password 1 to
    128 bytes, a WEP key 5 or 13 ASCII characters (or 10 or 26 hex digits). An SSID or
    password made only of hex digits is quoted so readers keep it as text; that follows
    the ZXing convention and is not verified on real Android or iOS devices.
    """
    return _run_payload(
        "wifi",
        _fields(
            {"ssid": ssid, "password": password, "security": security, "hidden": hidden}
        ),
    )


def vcard(  # noqa: PLR0913
    *,
    first_name: str | None = None,
    last_name: str | None = None,
    middle_name: str | None = None,
    prefix: str | None = None,
    suffix: str | None = None,
    full_name: str | None = None,
    nickname: str | None = None,
    organization: str | None = None,
    title: str | None = None,
    phones: Sequence[str | Typed] | None = None,
    emails: Sequence[str | Typed] | None = None,
    urls: Sequence[str] | None = None,
    address: PostalAddress | None = None,
    note: str | None = None,
    birthday: str | None = None,
) -> str:
    """Build a vCard 3.0 (lines end CRLF). ``birthday`` is ``YYYY-MM-DD``."""
    into = _fields(
        {
            "first_name": first_name,
            "last_name": last_name,
            "middle_name": middle_name,
            "prefix": prefix,
            "suffix": suffix,
            "full_name": full_name,
            "nickname": nickname,
            "organization": organization,
            "title": title,
            "note": note,
            "birthday": birthday,
        }
    )
    _typed(into, "phone", phones)
    _typed(into, "email", emails)
    _many(into, "url", urls)
    if address is not None:
        plain = {k: v for k, v in _mapping("address", address).items() if k != "type"}
        _nested(into, "", plain, _ADDRESS_KEYS)
        kinds = address.get("type")
        if kinds is not None:
            into.append(("address_type", _types("address_type", kinds)))
    return _run_payload("vcard", into)


def mecard(  # noqa: PLR0913
    *,
    first_name: str | None = None,
    last_name: str | None = None,
    nickname: str | None = None,
    organization: str | None = None,
    title: str | None = None,
    phones: Sequence[str] | None = None,
    emails: Sequence[str] | None = None,
    urls: Sequence[str] | None = None,
    address: PostalAddress | None = None,
    note: str | None = None,
    birthday: str | None = None,
) -> str:
    """Build a MECARD (compact Japanese contact format).

    Phone numbers: digits and ``+-.()/*# `` only.
    """
    into = _fields(
        {
            "first_name": first_name,
            "last_name": last_name,
            "nickname": nickname,
            "organization": organization,
            "title": title,
            "note": note,
            "birthday": birthday,
        }
    )
    _many(into, "phone", phones)
    _many(into, "email", emails)
    _many(into, "url", urls)
    if address is not None:
        _nested(into, "", address, _ADDRESS_KEYS)
    return _run_payload("mecard", into)


def mailto(
    *,
    to: str | Sequence[str],
    cc: str | Sequence[str] | None = None,
    bcc: str | Sequence[str] | None = None,
    subject: str | None = None,
    body: str | None = None,
) -> str:
    """``mailto:`` (RFC 6068). Line breaks in ``body`` are written as ``%0D%0A``."""
    return _run_payload(
        "mailto",
        _fields(
            {
                "to": _seq(to),
                "cc": _seq(cc),
                "bcc": _seq(bcc),
                "subject": subject,
                "body": body,
            }
        ),
    )


def _seq(value: str | Sequence[str] | None) -> object:
    """One value or a list of them (not a set or other iterable)."""
    if value is None or isinstance(value, str):
        return value
    if not isinstance(value, (list, tuple)):
        _fail("invalid_option", f"expected text or a list, not {value!r}")
    return list(value)


def matmsg(*, to: str, subject: str | None = None, body: str | None = None) -> str:
    """Build the Japanese ``MATMSG:`` email format."""
    return _run_payload("matmsg", _fields({"to": to, "subject": subject, "body": body}))


def tel(number: str) -> str:
    """``tel:`` and a number of digits and ``+-.()/*# ``."""
    return _run_payload("tel", [("number", _scalar("number", number))])


def sms(
    *,
    number: str | Sequence[str],
    message: str | None = None,
    format: Literal["smsto", "sms"] | None = None,  # noqa: A002
) -> str:
    """Build ``SMSTO:`` (default) or RFC 5724 ``sms:``.

    Several numbers need ``format="sms"``.
    """
    return _run_payload(
        "sms", _fields({"number": _seq(number), "message": message, "format": format})
    )


def geo(
    *,
    latitude: Number,
    longitude: Number,
    altitude: Number | None = None,
    query: str | None = None,
) -> str:
    """Build ``geo:`` (RFC 5870).

    Latitude -90..90, longitude -180..180, altitude in metres.
    """
    return _run_payload(
        "geo",
        _fields(
            {
                "latitude": latitude,
                "longitude": longitude,
                "altitude": altitude,
                "query": query,
            }
        ),
    )


def event(  # noqa: PLR0913
    *,
    summary: str,
    start: str,
    end: str | None = None,
    duration: str | None = None,
    location: str | None = None,
    description: str | None = None,
    organizer: str | None = None,
    url: str | None = None,
    uid: str | None = None,
    timestamp: str | None = None,
) -> str:
    """Build a ``VEVENT`` in a ``VCALENDAR`` (RFC 5545).

    Dates are ``YYYY-MM-DD`` (all day), ``YYYY-MM-DDTHH:MM[:SS]Z`` (UTC) or the same
    without ``Z`` (floating); ``end`` is after ``start`` and of the same kind.
    ``duration`` (ISO 8601, ``PT1H30M``) excludes ``end``.
    """
    return _run_payload(
        "event",
        _fields(
            {
                "summary": summary,
                "start": start,
                "end": end,
                "duration": duration,
                "location": location,
                "description": description,
                "organizer": organizer,
                "url": url,
                "uid": uid,
                "timestamp": timestamp,
            }
        ),
    )


def epc(  # noqa: PLR0913
    *,
    name: str,
    iban: str,
    bic: str | None = None,
    amount: Number | None = None,
    purpose: str | None = None,
    reference: str | None = None,
    text: str | None = None,
    information: str | None = None,
) -> str:
    """EPC069-12 SEPA credit transfer (Girocode); encode with ``variant="EPCQR"``.

    The IBAN is checked (mod 97), the amount is 0.01 to 999999999.99 euros,
    ``reference`` (an ISO 11649 ``RF`` reference is checked) excludes ``text``.
    """
    return _run_payload(
        "epc",
        _fields(
            {
                "name": name,
                "iban": iban,
                "bic": bic,
                "amount": amount,
                "purpose": purpose,
                "reference": reference,
                "text": text,
                "information": information,
            }
        ),
    )


def swiss_qr(  # noqa: PLR0913
    *,
    iban: str,
    creditor: SwissParty,
    currency: Literal["CHF", "EUR"],
    debtor: SwissParty | None = None,
    amount: Number | None = None,
    reference_type: Literal["QRR", "SCOR", "NON"] | None = None,
    reference: str | None = None,
    message: str | None = None,
    billing_information: str | None = None,
    alternative_scheme: str | Sequence[str] | None = None,
) -> str:
    """Build a Swiss QR bill (SPC 0200); encode with ``variant="SwissQR"``.

    The Swiss cross is a drawing option, not a parameter here: pass
    ``swiss_cross=True`` (with ``variant="SwissQR"``) to ``svg`` or
    ``image``.

    ``reference_type`` is derived from ``reference`` when absent; a QR-IBAN needs a
    QRR reference and ``currency="CHF"``. ``debtor`` is all of it or none. The amount
    is 0.01 to 999999999.99 without leading zeros (``0.00`` is only for the "DO NOT USE
    FOR PAYMENT" notice, guidelines 4.4, which is not checked). Parties give either
    structured fields or ``line1`` and ``line2`` (combined address type K, removed in
    guidelines v2.4: still accepted to reproduce existing bills, but a bank may reject
    it).
    """
    into = _fields(
        {
            "iban": iban,
            "currency": currency,
            "amount": amount,
            "reference_type": reference_type,
            "reference": reference,
            "message": message,
            "billing_information": billing_information,
            "alternative_scheme": _seq(alternative_scheme),
        }
    )
    for prefix, party in (("creditor", creditor), ("debtor", debtor)):
        _nested(into, f"{prefix}_", party, _PARTY_KEYS)
        if party is not None and (
            party.get("line1") is not None or party.get("line2") is not None
        ):
            into.append((f"{prefix}_address_type", "K"))
    return _run_payload("swiss_qr", into)


def upn_qr(  # noqa: PLR0913
    *,
    iban: str,
    creditor_name: str,
    creditor_town: str,
    creditor_street: str | None = None,
    payer_iban: str | None = None,
    deposit: bool | None = None,
    withdrawal: bool | None = None,
    payer_reference: str | None = None,
    payer_name: str | None = None,
    payer_street: str | None = None,
    payer_town: str | None = None,
    amount: Number | None = None,
    payment_date: str | None = None,
    urgent: bool | None = None,
    purpose_code: str | None = None,
    purpose: str | None = None,
    due_date: str | None = None,
    reference: str | None = None,
) -> str:
    """UPN QR, the Slovenian payment order; encode with ``variant="UPNQR"``.

    Layout and control sum follow the ZBS technical standard; no byte-exact specimen
    of a whole payload was available to test against. Dates are ``DD.MM.YYYY``;
    ``reference`` (and ``payer_reference``) is the model and the number together, at
    most 26 characters and no spaces, e.g. ``SI121234-5-67890``. Names, addresses and
    ``purpose`` may not start or end with a space.
    """
    return _run_payload(
        "upn_qr",
        _fields(
            {
                "iban": iban,
                "creditor_name": creditor_name,
                "creditor_town": creditor_town,
                "creditor_street": creditor_street,
                "payer_iban": payer_iban,
                "deposit": deposit,
                "withdrawal": withdrawal,
                "payer_reference": payer_reference,
                "payer_name": payer_name,
                "payer_street": payer_street,
                "payer_town": payer_town,
                "amount": amount,
                "payment_date": payment_date,
                "urgent": urgent,
                "purpose_code": purpose_code,
                "purpose": purpose,
                "due_date": due_date,
                "reference": reference,
            }
        ),
    )


__all__ = [
    "AddressType",
    "EmailType",
    "PhoneType",
    "PostalAddress",
    "SwissParty",
    "Typed",
    "epc",
    "event",
    "geo",
    "mailto",
    "matmsg",
    "mecard",
    "sms",
    "swiss_qr",
    "tel",
    "upn_qr",
    "url",
    "vcard",
    "wifi",
]  # fmt: skip
