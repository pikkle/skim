-- The HTML composer: a draft's formatted body. `body_text` stays alongside as
-- its plain-text twin (the text/plain part, previews, the AI co-author).
-- NULL for drafts written before this existed — the composer rebuilds those
-- from their text.
ALTER TABLE drafts ADD COLUMN body_html TEXT;
