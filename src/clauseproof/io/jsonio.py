"""输入输出边界：所有文件/标准输入读取都在这里发生。"""

import json
import os
import sys
from typing import Any, Dict


def read_json(path: str) -> Any:
    """从路径读 JSON（UTF-8）。"""
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def read_subject(source: str) -> Dict[str, Any]:
    """读判定输入；``-`` 表示 stdin。非 JSON 对象一律输入不合法。"""
    data = json.load(sys.stdin) if source == "-" else read_json(source)
    if not isinstance(data, dict):
        raise ValueError("输入必须是 JSON 对象")
    return data


def subject_label(source: str) -> str:
    return "<stdin>" if source == "-" else os.path.basename(source)


def dump_json(payload: Any) -> str:
    return json.dumps(payload, ensure_ascii=False, indent=2)
