-- Migration 0002: what each review round ended, as the depositor submitted it.
--
-- The submission's `payload`, copied by the transition that ends the round.
-- The `submissions` row is deleted by that same transaction, so without this
-- copy nothing would say what the round was about once it ended: the returned
-- draft carries RDU's substitutes, not the depositor's own values. NULL for
-- every round recorded before this column existed.
ALTER TABLE review_rounds ADD COLUMN submitted_payload TEXT;
