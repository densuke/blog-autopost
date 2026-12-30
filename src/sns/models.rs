use serde::Serialize;

/// AI生成によるポストであることを明示する既定の注記テキスト。
pub const DEFAULT_AI_GENERATED_NOTE: &str = "※ このポストはAIによる自動生成ポストです";

/// 有効なAI生成ポスト注記テキストを解決する。
///
/// カスタム文言が未指定または空白のみの場合は [`DEFAULT_AI_GENERATED_NOTE`] を返す。
pub fn resolve_ai_generated_note(custom: Option<&str>) -> &str {
    match custom.map(str::trim) {
        Some(note) if !note.is_empty() => note,
        _ => DEFAULT_AI_GENERATED_NOTE,
    }
}

/// 本文の末尾にAI生成ポストである旨の注記を付与する。
///
/// - `note` が空白のみの場合は `text` をそのまま返す。
/// - すでに `text` に `note`（前後空白除去後）が含まれている場合は二重付与しない。
/// - `text` の末尾の空白・改行は取り除いた上で `\n\n` 区切りで連結する。
/// - `text` が空または空白のみの場合は `note` のみを返す。
pub fn append_ai_generated_note(text: &str, note: &str) -> String {
    let trimmed_note = note.trim();
    if trimmed_note.is_empty() {
        return text.to_string();
    }
    if text.contains(trimmed_note) {
        return text.to_string();
    }
    let trimmed_text = text.trim_end();
    if trimmed_text.is_empty() {
        trimmed_note.to_string()
    } else {
        format!("{}\n\n{}", trimmed_text, trimmed_note)
    }
}

/// AI生成注記を末尾に付与したときに増える文字数（`\n\n` を含む）を返す。
pub fn ai_generated_note_overhead(custom: Option<&str>) -> usize {
    "\n\n".chars().count() + resolve_ai_generated_note(custom).chars().count()
}

/// SNSへ送信する投稿内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct PostContent {
    pub text: String,
    pub image_url: Option<String>,
    pub media_paths: Option<Vec<String>>,
    pub link_url: Option<String>,
    /// 添付メディアをセンシティブコンテンツとして扱うか（現状 Misskey のみ対応）
    #[serde(default)]
    pub sensitive: bool,
    /// AI生成によるポストであることを明示するか
    #[serde(default)]
    pub ai_generated: bool,
    /// AI生成である旨の注記テキスト（未指定時は既定の文言を使用）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_generated_note: Option<String>,
}

impl PostContent {
    /// この投稿で実際に使用するAI生成注記テキストを返す。
    pub fn effective_ai_generated_note(&self) -> &str {
        resolve_ai_generated_note(self.ai_generated_note.as_deref())
    }

    /// `ai_generated` が有効な場合にのみ、指定テキストの末尾へ注記を付与して返す。
    pub fn format_text_with_ai_note(&self, base_text: &str) -> String {
        if self.ai_generated {
            append_ai_generated_note(base_text, self.effective_ai_generated_note())
        } else {
            base_text.to_string()
        }
    }
}

/// SNSへの投稿結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PostResult {
    pub success: bool,
    pub post_id: Option<String>,
    pub error_message: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 既定の注記が文末に付与される() {
        let content = PostContent {
            text: "本文".to_string(),
            ai_generated: true,
            ..Default::default()
        };

        assert_eq!(
            content.format_text_with_ai_note(&content.text),
            format!("本文\n\n{}", DEFAULT_AI_GENERATED_NOTE)
        );
    }

    #[test]
    fn カスタム注記が指定された場合はその文言を使う() {
        let content = PostContent {
            text: "本文".to_string(),
            ai_generated: true,
            ai_generated_note: Some("  #AI生成  ".to_string()),
            ..Default::default()
        };

        assert_eq!(content.effective_ai_generated_note(), "#AI生成");
        assert_eq!(
            content.format_text_with_ai_note(&content.text),
            "本文\n\n#AI生成"
        );
    }

    #[test]
    fn 空白のみのカスタム注記は既定値へフォールバックする() {
        assert_eq!(
            resolve_ai_generated_note(Some("   \n\t  ")),
            DEFAULT_AI_GENERATED_NOTE
        );
        assert_eq!(resolve_ai_generated_note(None), DEFAULT_AI_GENERATED_NOTE);
    }

    #[test]
    fn 既に同じ注記が含まれていれば二重付与しない() {
        let text = format!("本文\n\n{}", DEFAULT_AI_GENERATED_NOTE);
        assert_eq!(
            append_ai_generated_note(&text, DEFAULT_AI_GENERATED_NOTE),
            text
        );
    }

    #[test]
    fn 末尾の空白や改行を整えて連結する() {
        assert_eq!(
            append_ai_generated_note("本文です  \n\n", "※ AI生成"),
            "本文です\n\n※ AI生成"
        );
    }

    #[test]
    fn 本文が空なら注記のみ返す() {
        assert_eq!(append_ai_generated_note("", "※ AI生成"), "※ AI生成");
        assert_eq!(append_ai_generated_note("   \n", "※ AI生成"), "※ AI生成");
    }

    #[test]
    fn 注記が空なら本文を変更しない() {
        assert_eq!(append_ai_generated_note("本文", "   "), "本文");
    }

    #[test]
    fn フラグ無効時は本文を変更しない() {
        let content = PostContent {
            text: "本文".to_string(),
            ai_generated: false,
            ai_generated_note: Some("※ AI生成".to_string()),
            ..Default::default()
        };

        assert_eq!(content.format_text_with_ai_note(&content.text), "本文");
    }

    #[test]
    fn 注記の文字数オーバーヘッドを正しく計算する() {
        assert_eq!(
            ai_generated_note_overhead(None),
            2 + DEFAULT_AI_GENERATED_NOTE.chars().count()
        );
        assert_eq!(ai_generated_note_overhead(Some("  ※ AI  ")), 2 + 4);
    }
}
