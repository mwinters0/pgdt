--
-- PostgreSQL database dump
--

\restrict cffArvGaU0DrRkxGLCcw64K9OHlyYfhoAPkMfFRQJhGswrkfTg1DsseGcCt4YR3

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
-- Name: cast; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public."cast" (
    id integer,
    v integer
);


ALTER TABLE public."cast" OWNER TO postgres;

--
-- Name: expression; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.expression (
    id integer,
    v integer[]
);


ALTER TABLE public.expression OWNER TO postgres;

--
-- Name: function_call; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.function_call (
    id integer,
    v text
);


ALTER TABLE public.function_call OWNER TO postgres;

--
-- Name: insert_select; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.insert_select (
    id integer,
    v text
);


ALTER TABLE public.insert_select OWNER TO postgres;

--
-- Name: on_conflict_update; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.on_conflict_update (
    id integer NOT NULL,
    v text
);


ALTER TABLE public.on_conflict_update OWNER TO postgres;

--
-- Name: operator; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.operator (
    id integer,
    v integer
);


ALTER TABLE public.operator OWNER TO postgres;

--
-- Name: readable; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.readable (
    id integer,
    v text
);


ALTER TABLE public.readable OWNER TO postgres;

--
-- Name: returning; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public."returning" (
    id integer,
    v text
);


ALTER TABLE public."returning" OWNER TO postgres;

--
-- Name: with_query; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.with_query (
    id integer,
    v text
);


ALTER TABLE public.with_query OWNER TO postgres;

--
-- Data for Name: cast; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public."cast" (id, v) FROM stdin;
1	1
2	2
\.


--
-- Data for Name: expression; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.expression (id, v) FROM stdin;
1	{1,2}
2	{3}
\.


--
-- Data for Name: function_call; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.function_call (id, v) FROM stdin;
1	a
2	b
\.


--
-- Data for Name: insert_select; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.insert_select (id, v) FROM stdin;
1	x
2	y
\.


--
-- Data for Name: on_conflict_update; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.on_conflict_update (id, v) FROM stdin;
1	x
2	y
\.


--
-- Data for Name: operator; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.operator (id, v) FROM stdin;
1	2
2	3
\.


--
-- Data for Name: readable; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.readable (id, v) FROM stdin;
1	kept
2	also kept
\.


--
-- Data for Name: returning; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public."returning" (id, v) FROM stdin;
1	x
2	y
\.


--
-- Data for Name: with_query; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.with_query (id, v) FROM stdin;
1	x
2	y
\.


--
-- Name: on_conflict_update on_conflict_update_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.on_conflict_update
    ADD CONSTRAINT on_conflict_update_pkey PRIMARY KEY (id);


--
-- PostgreSQL database dump complete
--

\unrestrict cffArvGaU0DrRkxGLCcw64K9OHlyYfhoAPkMfFRQJhGswrkfTg1DsseGcCt4YR3

