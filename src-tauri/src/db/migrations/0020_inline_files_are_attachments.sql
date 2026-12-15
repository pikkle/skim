-- Parts sent as `Content-Disposition: inline` were all hidden from the
-- attachment list, PDFs included (Apple Mail sends them that way). Only what
-- the body can show stays hidden: images, and parts the HTML points at by
-- `cid:`, and nameless text parts (an invite, Gmail's AMP variant). Everything
-- else becomes a real attachment — no refetch needed, the file is already on
-- disk.
UPDATE attachments SET is_inline = 0
 WHERE is_inline = 1
   AND coalesce(mime_type, '') NOT LIKE 'image/%'
   AND (content_id IS NULL OR content_id = '')
   AND NOT (coalesce(mime_type, '') LIKE 'text/%' AND filename IS NULL);
UPDATE messages SET has_attachments = 1
 WHERE has_attachments = 0
   AND id IN (SELECT message_id FROM attachments WHERE is_inline = 0);
