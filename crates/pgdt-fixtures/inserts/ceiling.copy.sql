--
-- PostgreSQL database dump
--

\restrict DahNPwwguEzaKnARc6780gHhfJwlaniyfTjgLxBWRAbyfFN1NJ4hn1o6TFp4be9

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
-- Name: bit_hex; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.bit_hex (
    id integer,
    v bit varying
);


ALTER TABLE public.bit_hex OWNER TO postgres;

--
-- Name: commented; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.commented (
    id integer,
    v text
);


ALTER TABLE public.commented OWNER TO postgres;

--
-- Name: dollar; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.dollar (
    id integer,
    v text
);


ALTER TABLE public.dollar OWNER TO postgres;

--
-- Name: escape_string; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.escape_string (
    id integer,
    v text
);


ALTER TABLE public.escape_string OWNER TO postgres;

--
-- Name: multiline; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.multiline (
    id integer,
    v text
);


ALTER TABLE public.multiline OWNER TO postgres;

--
-- Name: signed; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.signed (
    id integer,
    v numeric,
    w double precision
);


ALTER TABLE public.signed OWNER TO postgres;

--
-- Name: underscored; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.underscored (
    id bigint,
    v numeric
);


ALTER TABLE public.underscored OWNER TO postgres;

--
-- Name: unicode_escape; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.unicode_escape (
    id integer,
    v text
);


ALTER TABLE public.unicode_escape OWNER TO postgres;

--
-- Data for Name: bit_hex; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.bit_hex (id, v) FROM stdin;
1	00011111
2	1010
\.


--
-- Data for Name: commented; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.commented (id, v) FROM stdin;
1	one
2	two
\.


--
-- Data for Name: dollar; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.dollar (id, v) FROM stdin;
1	it's
2	a $ sign and a 'quote'
3	tagged; with (parens)
\.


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
-- Data for Name: multiline; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.multiline (id, v) FROM stdin;
1	first line\nsecond; line (with parens)\n
2	\n
\.


--
-- Data for Name: signed; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.signed (id, v, w) FROM stdin;
1	1	1500
2	1.5	-0.25
\.


--
-- Data for Name: underscored; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.underscored (id, v) FROM stdin;
1000000	1000.0001
2	0
\.


--
-- Data for Name: unicode_escape; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.unicode_escape (id, v) FROM stdin;
1	data
2	café
3	d!a
\.


--
-- PostgreSQL database dump complete
--

\unrestrict DahNPwwguEzaKnARc6780gHhfJwlaniyfTjgLxBWRAbyfFN1NJ4hn1o6TFp4be9

