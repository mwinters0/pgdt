--
-- PostgreSQL database dump
--

\restrict XG3TRrq4XYbjAKscfTa441aVIGnzudiGVncTx07E3DDA5AIJJxWJt7xDOf5E7fa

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
-- Name: backslashes; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.backslashes (
    id integer,
    v text,
    w text
);


ALTER TABLE public.backslashes OWNER TO postgres;

--
-- Data for Name: backslashes; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.backslashes (id, v, w) FROM stdin;
1	back\\slash	plain
2	\\	it's
3	two\\\\ and a quote '	\N
4	line\nbreak\\	\t
\.


--
-- PostgreSQL database dump complete
--

\unrestrict XG3TRrq4XYbjAKscfTa441aVIGnzudiGVncTx07E3DDA5AIJJxWJt7xDOf5E7fa

