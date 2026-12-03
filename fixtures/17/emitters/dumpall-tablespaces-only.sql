--
-- PostgreSQL database cluster dump
--

\restrict 7awjFzJg4tF32DBULz6kXfdztjc8QepaV3ok1GOxoKUMjH4jj8h3g8RCZq6AYKM

SET default_transaction_read_only = off;

SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;

--
-- Tablespaces
--

CREATE TABLESPACE emitters_ts OWNER postgres LOCATION '/var/lib/postgresql/emitters_tablespace';
ALTER TABLESPACE emitters_ts SET (seq_page_cost=1.5);
COMMENT ON TABLESPACE emitters_ts IS 'the emitters fixture''s tablespace';


\unrestrict 7awjFzJg4tF32DBULz6kXfdztjc8QepaV3ok1GOxoKUMjH4jj8h3g8RCZq6AYKM

--
-- PostgreSQL database cluster dump complete
--

