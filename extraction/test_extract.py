import json
from pathlib import Path
import subprocess
import sys
import unittest


class ExtractionTest(unittest.TestCase):
    def run_extractor(self, data):
        return subprocess.run(
            [sys.executable, "-I", Path(__file__).with_name("extract.py")],
            text=True, input=json.dumps(data, ensure_ascii=False), capture_output=True,
        )

    def test_fields(self):
        result = self.run_extractor([
            "契約締結日：2026年12月20日\n契約金額：120,000円\n会社名：株式会社青葉",
            "  担当者　山田 太郎  \n備考：100円\n契約金額：2026年12月20日\n日付：不明\n担当者：未定\n見積金額：500円",
        ])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertEqual(json.loads(result.stdout), [
            dict(page=0, field="契約締結日", value="2026年12月20日", evidence="契約締結日：2026年12月20日"),
            dict(page=0, field="契約金額", value="120,000円", evidence="契約金額：120,000円"),
            dict(page=0, field="会社名", value="株式会社青葉", evidence="会社名：株式会社青葉"),
            dict(page=1, field="担当者", value="山田 太郎", evidence="  担当者　山田 太郎  "),
            dict(page=1, field="見積金額", value="500円", evidence="見積金額：500円"),
        ])

    def test_bad_input(self):
        result = self.run_extractor({"page": "機密情報"})
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("機密情報", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
