--
-- PostgreSQL database dump
--

\restrict zNUvav1d65ZnYR0ghrcfqMdfmuASdfsIK33BtPU4xPqaTw5ETnNgf0KIZGv5ecc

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

--
-- Data for Name: escape_string; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.escape_string (id, v) FROM stdin;
1	a\nb
2	back\\slash
3	A
4	é
\.


--
-- Data for Name: signed; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.signed (id, v, w) FROM stdin;
1	1	1500
2	1.5	-0.25
\.


--
-- PostgreSQL database dump complete
--

\unrestrict zNUvav1d65ZnYR0ghrcfqMdfmuASdfsIK33BtPU4xPqaTw5ETnNgf0KIZGv5ecc

