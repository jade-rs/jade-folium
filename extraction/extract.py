import json
import os
import re
import sys
from pathlib import Path

os.environ.update(HF_HUB_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1", TRANSFORMERS_OFFLINE="1")

MODEL = Path(__file__).resolve().parent / "model"
# The nearest example selects the allowed value shape. Preserve the source label.
FIELDS = {
    "契約締結日 契約日 発行日 請求日 支払期限 有効期限 日付 開始日 終了日 納期": (
        r"(?:(?:令和|平成|昭和)(?:元|\d{1,2})|\d{4})\s*年\s*\d{1,2}\s*月\s*\d{1,2}\s*日"
        r"|\d{4}[-./／]\d{1,2}[-./／]\d{1,2}"
    ),
    "契約金額 金額 合計 合計金額 請求額 請求金額 ご請求金額 お支払金額 小計 消費税 料金": (
        r"[¥￥]\s*\d[\d,，]*(?:\s*円)?|\d[\d,，]*\s*円"
    ),
    "会社名 企業名 法人名 社名 発行元 取引先 請求先 契約者名": (
        r"[^:：。]{0,40}(?:株式会社|合同会社|有限会社|一般社団法人|（株）|\(株\))[^:：。]{0,40}"
    ),
    "氏名 担当者 担当者名 代表者 代表取締役 お名前 署名": (
        r"(?!(?:不明|未定|なし|未記入|該当なし)$)(?!.*(?:株式会社|合同会社|有限会社))[一-龥々ぁ-んァ-ヶー]{1,8}\s*[一-龥々ぁ-んァ-ヶー]{1,8}"
    ),
}
PAIR = re.compile(r"\s*([^\s:：]{1,24})(?:\s*[:：]\s*|\s+)(.{1,96}?)\s*")


def classify(labels):
    import torch
    from transformers import AutoModel, AutoTokenizer

    tokenizer = AutoTokenizer.from_pretrained(MODEL, local_files_only=True)
    model = AutoModel.from_pretrained(MODEL, local_files_only=True, use_safetensors=True).eval()

    @torch.inference_mode()
    def encode(texts):
        batch = tokenizer(["トピック: " + s for s in texts], padding=True, return_tensors="pt")
        mask = batch.attention_mask.unsqueeze(-1)
        pooled = (model(**batch).last_hidden_state * mask).sum(1) / mask.sum(1)
        return torch.nn.functional.normalize(pooled)

    anchors = [encode(examples.split()) for examples in FIELDS]
    for start in range(0, len(labels), 64):
        chunk = labels[start:start + 64]
        vectors = encode(chunk)
        scores = torch.stack([(vectors @ a.T).amax(1) for a in anchors], dim=1)
        for label, row in zip(chunk, scores):
            (best, second), indices = row.topk(2)
            if best >= 0.78 and best - second >= 0.04:
                yield label, list(FIELDS.values())[indices[0]]


def extract(pages):
    candidates = []
    for page, text in enumerate(pages):
        for line in text.splitlines():
            if match := PAIR.fullmatch(line):
                field, value = match.groups()
                if any(re.fullmatch(pattern, value) for pattern in FIELDS.values()):
                    candidates.append(dict(page=page, field=field, value=value, evidence=line))
    if not candidates:
        return []
    patterns = dict(classify(list(dict.fromkeys(item["field"] for item in candidates))))
    return [item for item in candidates if re.fullmatch(patterns.get(item["field"], ""), item["value"])]


if __name__ == "__main__":
    try:
        pages = json.load(sys.stdin)
        if not isinstance(pages, list) or not all(isinstance(page, str) for page in pages):
            raise ValueError
        print(json.dumps(extract(pages), ensure_ascii=False))
    except Exception:
        sys.exit("Local field extraction failed")
