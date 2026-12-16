-- is75 — the MEDIA BANK stores its bytes in Cloudflare R2 (kanban t_397e80be, David 2026-12-16).
--
-- WHY. The media bank's images used to live in the `bytes` bytea column of `library_media`. Picture
-- bytes in Postgres bloat the backups and are not what the rest of the fleet does: the object lives
-- in the app's own Cloudflare R2 bucket under `incentiveswift/<account_id>/<id>.<ext>` and the row
-- carries the bucket key (`r2_key`). Nothing is written to local disk (the container is
-- image-baked; a run-time file dies with the next recreate).
--
-- ADDITIVE: legacy rows (none at cutover) keep `bytes` and a NULL `r2_key` and still serve from the
-- database; every NEW upload stores `r2_key` and leaves `bytes` empty. The shape check pins the
-- key prefix to the owning account.

ALTER TABLE public.library_media
    ADD COLUMN IF NOT EXISTS r2_key text;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
         WHERE conname = 'library_media_r2_key_shape'
           AND conrelid = 'public.library_media'::regclass
    ) THEN
        ALTER TABLE public.library_media
            ADD CONSTRAINT library_media_r2_key_shape
            CHECK (r2_key IS NULL OR r2_key LIKE 'incentiveswift/' || account_id::text || '/%');
    END IF;
END $$;

COMMENT ON COLUMN public.library_media.r2_key IS
    'Cloudflare R2 object key (incentiveswift/<account_id>/<id>.<ext>) — kanban t_397e80be. Never '
    'a URL: the serving host is deployment configuration (R2_ACCOUNT_ID / R2_BUCKET). NULL only '
    'for a legacy row whose bytes still sit in `bytes`.';
