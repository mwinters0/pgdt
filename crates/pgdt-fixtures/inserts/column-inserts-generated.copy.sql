--
-- PostgreSQL database dump
--

\restrict E7YKlvuxnzV4eYoODHEjryWCLu5Dq5bm3gCoqU3JKy7xSj1C7eTh37g3oEqFepK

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

COPY public.all_generated  FROM stdin;



\.


--
-- Data for Name: some_generated; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.some_generated (id) FROM stdin;
1
2
\.


--
-- PostgreSQL database dump complete
--

\unrestrict E7YKlvuxnzV4eYoODHEjryWCLu5Dq5bm3gCoqU3JKy7xSj1C7eTh37g3oEqFepK

