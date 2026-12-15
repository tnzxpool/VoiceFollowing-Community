"""Check that UI catalogues are UTF-8 and cover all static application copy."""

from __future__ import annotations

import ast
from collections import Counter
from functools import lru_cache
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import subprocess
import unittest
import unicodedata


ROOT = Path(__file__).resolve().parent
LANGUAGES = ("it", "en", "es", "fr", "de", "ru", "ja", "ko", "zh-Hans", "zh-Hant",
             "bg", "hr", "cs", "da", "nl", "et", "fi", "el", "hu", "ga", "lv", "lt",
             "mt", "pl", "pt", "ro", "sk", "sl", "sv", "sq")
UNCHANGED = {
    "VoiceFollowing", "VF", "SONGS", "LIVE", "Audio", "Breakout", "Breakout 🎮", "htnzlab.it ↗", "←", "→",
    "Summer Breeze", "Seals & Crofts",
    "I Can’t Tell You Why", "Eagles", "Ventura Highway", "America",
    "Seals & Crofts - Summer Breeze\nEagles - I Can’t Tell You Why",
}


def catalogue() -> list[list[str]]:
    rows = []
    for line in (ROOT / "i18n.js").read_text(encoding="utf-8").splitlines():
        candidate = line.strip()
        if candidate.startswith("['"):
            rows.append(ast.literal_eval(candidate.rstrip(",")))
    return rows


def additional_catalogue() -> dict[str, list[str]]:
    source = (ROOT / "i18n.js").read_text(encoding="utf-8")
    match = re.search(r"const extraTranslations = (\{.*?\});\s*// END GENERATED ADDITIONAL LOCALES", source, re.S)
    if not match:
        raise AssertionError("Additional offline translations are missing")
    return ast.literal_eval(match.group(1))


@lru_cache(maxsize=1)
def runtime_catalogue() -> dict[str, dict[str, str]]:
    source = (ROOT / "i18n.js").read_text(encoding="utf-8")
    resources, browser_setup, _ = source.partition("  const languageSelect = document.querySelector")
    if not browser_setup:
        raise AssertionError("Translation resources must be defined before the browser setup")
    encoded = subprocess.run(
        ["node", "-"], input="console.log(JSON.stringify(" + resources + "return resources;})()));",
        cwd=ROOT, encoding="utf-8", stdout=subprocess.PIPE, check=True).stdout
    return {language: value["translation"] for language, value in json.loads(encoded).items()}


class VisibleText(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.strings: set[str] = set()

    def handle_data(self, value: str) -> None:
        text = value.strip().replace("'", "’")
        if text and any(char.isalpha() for char in text) and not text.startswith(
            ("🇮", "🇬", "🇪", "🇫", "🇩", "🇷", "🇯", "🇰", "🇨", "🇹")
        ):
            self.strings.add(text)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        for name, value in attrs:
            if name in {"placeholder", "aria-label", "title"} and value:
                self.strings.add(value.replace("'", "’"))


class TranslationCatalogueTest(unittest.TestCase):
    def test_static_copy_and_unicode(self) -> None:
        rows = catalogue()
        self.assertTrue(rows)
        self.assertTrue(all(len(row) == 10 for row in rows))
        self.assertFalse([key for key, count in Counter(row[0] for row in rows).items() if count > 1])
        extra = additional_catalogue()
        self.assertEqual(set(extra), set(LANGUAGES[10:]))
        self.assertTrue(all(len(values) == len(rows) for values in extra.values()))
        for values in [*rows, *extra.values()]:
            for value in values:
                self.assertTrue(value)
                self.assertEqual(value.encode("utf-8").decode("utf-8"), value)
                self.assertFalse([char for char in value if unicodedata.category(char) in {"Cc", "Cs"}])
        source = (ROOT / "i18n.js").read_text(encoding="utf-8")
        codes = re.search(r"const languageCodes = (\[[^;]+\]);", source)
        self.assertIsNotNone(codes)
        self.assertEqual(tuple(ast.literal_eval(codes.group(1))), LANGUAGES)
        visible = VisibleText()
        visible.feed((ROOT / "index.html").read_text(encoding="utf-8"))
        self.assertNotIn('registration-dialog', (ROOT / 'index.html').read_text(encoding='utf-8'))
        runtime = runtime_catalogue()
        self.assertEqual(set(runtime), set(LANGUAGES))
        missing = visible.strings - set(runtime["en"]) - UNCHANGED
        self.assertEqual(missing, set(), f"Untranslated static UI: {sorted(missing)}")

    def test_studio_and_manual_all_locales(self) -> None:
        manual = (ROOT / "Manuale.html").read_text(encoding="utf-8")
        copies = json.loads(re.search(r"const copy=(.+?);\n", manual)[1])
        self.assertEqual(set(copies), set(LANGUAGES))
        for lang, terms in runtime_catalogue().items():
            for key in ["Estrai traccia", "Trova testo", "Opzioni testo", "blocchi completati", "Separazione residua"]:
                self.assertTrue(terms[key].strip(), (lang, key))
            self.assertEqual(len(copies[lang]), len(copies["it"]))
            self.assertTrue(all(x.strip() for x in copies[lang]))

    def test_explicit_client_keys_are_in_catalogue(self) -> None:
        source = (ROOT / "app.js").read_text(encoding="utf-8")
        referenced = set(re.findall(r"\btr\('([^']+)'", source))
        runtime = runtime_catalogue()
        missing = referenced - set(runtime["en"])
        self.assertEqual(missing, set(), f"Missing translated UI keys: {sorted(missing)}")


if __name__ == "__main__":
    unittest.main()
