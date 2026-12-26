"""Texts for QR codes: a Wi-Fi login, a contact, an email, a payment and so on.

Each function checks and escapes its values and returns the text to pass as the data
of a `"QRCode"`. A value that the text can't carry raises `WriteError`; nothing is
changed silently.

Example:
    >>> from tapirscan.write import payload, svg
    >>> login = payload.wifi(ssid="Cafe", password="correct horse")
    >>> page = svg("QRCode", login)

"""

from __future__ import annotations

import sys
from collections.abc import Iterable, Mapping, Sequence
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal, InvalidOperation
from numbers import Real
from typing import TYPE_CHECKING, Literal, NoReturn, TypedDict, cast

from ._native import WriteError, run

if sys.version_info >= (3, 11):
    from typing import NotRequired
elif TYPE_CHECKING:
    from typing_extensions import NotRequired

if TYPE_CHECKING:
    from ._registry import WriteErrorCode

Number = int | float | Decimal | str
"""A number, or its exact text: an amount given as text keeps its trailing zeros."""
PhoneType = Literal[
    "HOME", "WORK", "CELL", "FAX", "VOICE", "PAGER", "MSG", "VIDEO", "CAR", "ISDN",
    "MODEM", "BBS", "PCS", "PREF",
]  # fmt: skip
"""What a phone number of a `vcard` is for."""
EmailType = Literal["INTERNET", "HOME", "WORK", "PREF", "X400"]
"""What an email address of a `vcard` is for."""
AddressType = Literal["DOM", "INTL", "POSTAL", "PARCEL", "HOME", "WORK", "PREF"]
"""What the postal address of a `vcard` is for."""


class Typed(TypedDict):
    """A phone number or email address of a `vcard` that says what it is for."""

    value: str
    """The phone number or email address."""
    type: NotRequired[str | Sequence[str]]
    """One `PhoneType` or `EmailType`, or a list of them."""


class PostalAddress(TypedDict, total=False):
    """The postal address of a contact; only a `vcard` takes `type`."""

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
    """One `AddressType`, or a list of them."""


class SwissParty(TypedDict, total=False):
    """A party of a `swiss_qr` bill: single fields, or `line1` and `line2`."""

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
    """First address line, instead of the single fields."""
    line2: str
    """Second address line, instead of the single fields."""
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


def _fail(code: WriteErrorCode, message: str) -> NoReturn:
    raise WriteError(code, message)


def _scalar(name: str, value: object) -> str:
    if isinstance(value, str):
        return value
    if name.endswith(_NUMBERS) and isinstance(value, (Real, Decimal)):
        return _number(name, value)
    if isinstance(value, bool) and name in _FLAGS:
        return "true" if value else "false"
    if isinstance(value, date) and (text := _date(name, value)):
        return text
    if isinstance(value, timedelta) and name == "duration":
        return _duration(value)
    _fail("invalid_option", f"`{name}` has the wrong type: {value!r}")


def _date(name: str, value: date) -> str | None:
    """Write a date, or a time to the second, as its field wants it."""
    if isinstance(value, datetime):
        if name in {"birthday", "payment_date", "due_date"}:
            _fail("invalid_option", f"`{name}` needs a `date` without a time")
        if name not in {"start", "end", "timestamp"}:
            return None
        if value.tzinfo is None:
            return value.isoformat(timespec="seconds")
        utc = value.astimezone(timezone.utc).replace(tzinfo=None)
        return utc.isoformat(timespec="seconds") + "Z"
    if name in {"payment_date", "due_date"}:
        return value.strftime("%d.%m.%Y")
    return value.isoformat() if name in {"start", "end", "birthday"} else None


def _duration(value: timedelta) -> str:
    """Write a length of time in ISO 8601."""
    minutes, seconds = divmod(value.seconds, 60)
    days = f"P{value.days}D" if value.days else "P"
    if value.days and not value.seconds:
        return days
    return f"{days}T{minutes // 60}H{minutes % 60}M{seconds}S"


def _number(name: str, value: object) -> str:
    """Write a number as plain decimal text, never an exponent.

    Other kinds are a wrong type.

    The JavaScript binding writes the same text for the same number: a float has no
    trailing zeros (`5.0` is `5`, like JavaScript's `5`), `-0` is `0`, a `Decimal`
    keeps its digits (`Decimal("2.50")` is `2.50`).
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
    """One field; `None` leaves it out. A list repeats it where that is allowed."""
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


def _mapping(name: str, value: object) -> Mapping[str, object]:
    if not isinstance(value, Mapping):
        _fail("invalid_option", f"`{name}` must be a mapping, not {value!r}")
    return cast("Mapping[str, object]", value)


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
    lines = ["op=payload", f"kind={kind}"]
    lines.extend(f"field.{k}={_hex(k, v)}" for k, v in fields)
    return run(lines)[1].decode()


def _check(options: Mapping[str, object], allowed: Sequence[str]) -> None:
    for key in options:
        if key not in allowed:
            _fail("invalid_option", f"unknown payload option: {key}")


def url(url: str) -> str:
    """Check a web address or other URI and return it."""
    return _run_payload("url", [("url", _scalar("url", url))])


def wifi(
    *,
    ssid: str,
    password: str | None = None,
    security: Literal["WPA", "WEP", "SAE", "nopass"] | None = None,
    hidden: bool | None = None,
) -> str:
    """Build the login of a Wi-Fi network, which phones offer to join.

    A name or password made only of hex digits is put in quotes, so that readers take it
    as text. ZXing does the same; it is untested on Android and iOS devices.

    Args:
        ssid: The name of the network.
        password: For WPA 8 to 63 bytes of UTF-8 or 64 hex digits, for SAE 1 to 128
            bytes, for WEP 5 or 13 ASCII characters or 10 or 26 hex digits.
        security: `"WPA"` by default with a password, and `"nopass"` without.
        hidden: Whether the network doesn't broadcast its name.

    Raises:
        WriteError: A value has the wrong type or length, or doesn't fit `security`.

    Example:
        >>> wifi(ssid="Cafe", password="correct horse")
        'WIFI:T:WPA;S:"Cafe";P:correct horse;;'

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
    birthday: str | date | None = None,
) -> str:
    r"""Build a contact as a vCard 3.0, the format that most address books import.

    Args:
        first_name: Given name.
        last_name: Family name.
        middle_name: Further given names.
        prefix: Title before the name, such as `"Dr."`.
        suffix: Text behind the name, such as `"Jr."`.
        full_name: The name as shown; by default it is put together from the parts.
        nickname: Nickname.
        organization: Company or other organization.
        title: Job title.
        phones: Phone numbers as text, or as `Typed` with what they are for.
        emails: Email addresses, like `phones`.
        urls: Web addresses.
        address: One postal address.
        note: Free text.
        birthday: A `date`, or text as `YYYY-MM-DD`.

    Raises:
        WriteError: The names and the organization are all missing, or a value has the
            wrong type or form.

    Example:
        >>> contact = vcard(
        ...     first_name="Ada",
        ...     last_name="Lovelace",
        ...     phones=[{"value": "+44 20 7946 0000", "type": "WORK"}],
        ... )
        >>> contact.split("\r\n")[:3]
        ['BEGIN:VCARD', 'VERSION:3.0', 'N:Lovelace;Ada;;;']

    """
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
    birthday: str | date | None = None,
) -> str:
    """Build a contact as a MECARD, a Japanese format shorter than `vcard`.

    It needs a `last_name`. Phone numbers have only digits, spaces and `+-.()/*#`, and
    `birthday` is a `date`, or text as `YYYY-MM-DD`.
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
    """Build a `mailto:` link (RFC 6068), which opens a new email."""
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
    """Build an email in the Japanese `MATMSG:` format; `mailto` is more common."""
    return _run_payload("matmsg", _fields({"to": to, "subject": subject, "body": body}))


def tel(number: str) -> str:
    """Build a `tel:` link from a number of digits and `-.()*#`, perhaps after a `+`."""
    return _run_payload("tel", [("number", _scalar("number", number))])


def sms(
    *,
    number: str | Sequence[str],
    message: str | None = None,
    format: Literal["smsto", "sms"] | None = None,  # noqa: A002
) -> str:
    """Build a text message as `SMSTO:`, or as an `sms:` link (RFC 5724).

    Several numbers need `format="sms"`.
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
    """Build a place on the map as a `geo:` link (RFC 5870).

    `latitude` goes from -90 to 90 and `longitude` from -180 to 180 degrees; `altitude`
    is in metres. `query` is a search text that some map apps use.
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
    start: str | date,
    end: str | date | None = None,
    duration: str | timedelta | None = None,
    location: str | None = None,
    description: str | None = None,
    organizer: str | None = None,
    url: str | None = None,
    uid: str | None = None,
    timestamp: str | datetime | None = None,
) -> str:
    """Build a calendar entry (a `VEVENT` in a `VCALENDAR`, RFC 5545).

    `start` and `end` are a `date` for whole days or a `datetime`, which is written in
    UTC if it has a time zone and as local time if not. As text, they are `YYYY-MM-DD`,
    `YYYY-MM-DDTHH:MM[:SS]Z` for UTC, or the same without `Z`. `end` has the
    same form as `start`; for whole days, it is the day after the last one. Instead of
    `end`, `duration` takes a `timedelta`, or a length in ISO 8601 such as `PT1H30M`.
    `timestamp` needs a time zone.

    Example:
        >>> from datetime import datetime, timedelta, timezone
        >>> start = datetime(2027, 3, 1, 18, 30, tzinfo=timezone.utc)
        >>> party = event(summary="Party", start=start, duration=timedelta(hours=3))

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
    """Build a SEPA credit transfer (EPC069-12, Girocode), which banking apps fill in.

    Draw it with `variant="EPCQR"`.

    Args:
        name: Name of the payee.
        iban: Account of the payee; its check digits are checked.
        bic: Bank of the payee.
        amount: From 0.01 to 999999999.99 euros; without it the payer enters one.
        purpose: Purpose code of four upper-case letters, such as `"CHAR"`.
        reference: Structured reference; one with `RF` (ISO 11649) is checked.
        text: Free text for the payee, instead of `reference`.
        information: Note for the payer.

    Raises:
        WriteError: A check fails, a value is too long, or both `reference` and `text`
            are given.

    Example:
        >>> from tapirscan.write import svg
        >>> transfer = epc(
        ...     name="Red Cross", iban="DE89370400440532013000", amount="12.50"
        ... )
        >>> page = svg("QRCode", transfer, variant="EPCQR")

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
    """Build a Swiss QR bill (SPC 0200).

    Draw it with `variant="SwissQR"`, and add `swiss_cross=True` for the cross in the
    middle.

    `reference_type` follows from `reference` if it is absent; a QR-IBAN needs a QRR
    reference and `currency="CHF"`. `debtor` is all of it or none. The amount is 0.01 to
    999999999.99 without leading zeros. An amount of `0.00` is only for the notice "DO
    NOT USE FOR PAYMENT" (guidelines 4.4), which is not checked. The guidelines v2.4
    removed `line1` and `line2` of a party (address type K): they still work, to
    reproduce existing bills, but a bank may reject them.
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
    payment_date: str | date | None = None,
    urgent: bool | None = None,
    purpose_code: str | None = None,
    purpose: str | None = None,
    due_date: str | date | None = None,
    reference: str | None = None,
) -> str:
    """Build a UPN QR, the Slovenian payment order.

    Draw it with `variant="UPNQR"`.

    Dates are a `date`, or text as `DD.MM.YYYY`. `reference` and `payer_reference` hold
    the model and the number together, at most 26 characters without spaces, such as
    `SI121234-5-67890`.
    Names, addresses and `purpose` may not start or end with a space. Layout and control
    sum follow the ZBS technical standard, but no official example of a whole payload
    was available to test against.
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
