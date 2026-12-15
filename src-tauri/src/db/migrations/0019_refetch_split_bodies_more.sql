-- 0018 missed Apple Mail bodies whose split is around inline *images* (a
-- signature logo) rather than a file. An inline part with no Content-ID can't
-- be referenced from the HTML, so it only exists because the body was cut in
-- pieces around it: refetch those too, to be read whole.
UPDATE messages SET body_state = 0
 WHERE body_state = 1
   AND id IN (SELECT message_id FROM attachments
               WHERE is_inline = 1
                 AND (content_id IS NULL OR content_id = ''));
