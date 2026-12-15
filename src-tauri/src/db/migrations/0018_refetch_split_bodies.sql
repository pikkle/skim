-- Bodies split around an attachment (Apple Mail does this whenever a file is
-- attached) were stored with only their first HTML part, losing the quoted
-- thread and any comments written into it. Mark those messages as not fetched
-- so they come down again, read whole, the next time they are opened. The
-- signature of such a body: an inline part that isn't an image.
UPDATE messages SET body_state = 0
 WHERE body_state = 1
   AND id IN (SELECT message_id FROM attachments
               WHERE is_inline = 1
                 AND coalesce(mime_type, '') NOT LIKE 'image/%');
