--
-- `pg_dump --column-inserts` output of PostgreSQL 18.6, unedited:
-- `all_generated`, whose every column is generated, is written
-- `DEFAULT VALUES` a row, and `some_generated` names its one stored
-- column. column-inserts-generated.copy.sql is the `COPY` dump.
--

--
-- PostgreSQL database dump
--

\restrict 1nXXHPjmypkhe6zR3MYzXpVZd8qCSCaJPs7uN5lvPD7IRZ3SNeqegraceuTRzbS

-- Dumped from database version 18.6 (Debian 18.6-1.pgdg13+2)
-- Dumped by pg_dump version 18.6 (Debian 18.6-1.pgdg13+2)

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: all_generated; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.all_generated (
    a integer GENERATED ALWAYS AS (1) STORED,
    b text GENERATED ALWAYS AS ('b'::text) STORED
);


ALTER TABLE public.all_generated OWNER TO postgres;

--
-- Name: some_generated; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.some_generated (
    id integer,
    doubled integer GENERATED ALWAYS AS ((id * 2)) STORED
);


ALTER TABLE public.some_generated OWNER TO postgres;

--
-- Data for Name: all_generated; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.all_generated DEFAULT VALUES;
INSERT INTO public.all_generated DEFAULT VALUES;
INSERT INTO public.all_generated DEFAULT VALUES;


--
-- Data for Name: some_generated; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.some_generated (id) VALUES (1);
INSERT INTO public.some_generated (id) VALUES (2);


--
-- PostgreSQL database dump complete
--

\unrestrict 1nXXHPjmypkhe6zR3MYzXpVZd8qCSCaJPs7uN5lvPD7IRZ3SNeqegraceuTRzbS

