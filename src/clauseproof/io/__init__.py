"""输入输出包：JSON 读取、路径边界、输出呈现。CLI 与器官都不直接拼格式字符串。"""

from clauseproof.io.jsonio import dump_json, read_json, read_subject, subject_label
from clauseproof.io.render import emit

__all__ = ["read_json", "read_subject", "subject_label", "dump_json", "emit"]
