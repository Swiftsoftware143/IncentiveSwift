-- is67_integration_catalogue_tenant_exempt.sql
-- The Integration Center catalogue table (seeded by zz…_is66_integration_catalogue.sql) is
-- platform-global: the five connectable providers are the same for every tenant, so it must be
-- documented GLOBAL and listed in tenant_exempt_tables — the ledger the boot gate reads — or the
-- app refuses to serve (TENANT GATE FAILED). `integration_catalogue` is also added to the GLOBAL
-- dict in scripts/arch/gen-tenant-isolation-sql.py so a future re-emit keeps it.

DELETE FROM public.tenant_exempt_tables WHERE table_name = 'integration_catalogue';

INSERT INTO public.tenant_exempt_tables (table_name, reason) VALUES
    ('integration_catalogue', 'the Integration Center''s provider catalogue — the five connectable providers, platform-wide');
