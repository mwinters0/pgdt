--
-- Hand-edited `pg_dump --inserts` output of PostgreSQL 18.6, not a generated
-- fixture: every table but `readable` opens with a statement past the
-- ceiling of docs/design/roadmap-P8-inserts.md, "Which statements are read"
-- -- a cast, an operator, a function call, an array constructor,
-- `INSERT ... SELECT`, `ON CONFLICT DO UPDATE` (its key moved ahead of the
-- data so the restore holds it), `RETURNING`, a `WITH` -- and goes on with
-- one inside it. Restored by that server, it reads as refused.copy.sql.
--

--
-- PostgreSQL database dump
--

\restrict MyUeRdJ0HnQp0NePsByzZ8q7xMF5URmQnQFd4atGIuOgUyEHWVESnB25rkv3jAP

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
-- Name: on_conflict_update on_conflict_update_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.on_conflict_update
    ADD CONSTRAINT on_conflict_update_pkey PRIMARY KEY (id);


--
-- Data for Name: cast; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public."cast" VALUES (1, '1'::integer);
INSERT INTO public."cast" VALUES (2, CAST('2' AS integer));


--
-- Data for Name: expression; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.expression VALUES (1, ARRAY[1, 2]);
INSERT INTO public.expression VALUES (2, '{3}');


--
-- Data for Name: function_call; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.function_call VALUES (1, lower('A'));
INSERT INTO public.function_call VALUES (2, 'b');


--
-- Data for Name: insert_select; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.insert_select SELECT 1, 'x';
INSERT INTO public.insert_select VALUES (2, 'y');


--
-- Data for Name: on_conflict_update; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.on_conflict_update VALUES (1, 'x') ON CONFLICT (id) DO UPDATE SET v = EXCLUDED.v;
INSERT INTO public.on_conflict_update VALUES (2, 'y');


--
-- Data for Name: operator; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.operator VALUES (1, 1 + 1);
INSERT INTO public.operator VALUES (2, 3);


--
-- Data for Name: readable; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.readable VALUES (1, 'kept');
INSERT INTO public.readable VALUES (2, 'also kept');


--
-- Data for Name: returning; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public."returning" VALUES (1, 'x') RETURNING id;
INSERT INTO public."returning" VALUES (2, 'y');


--
-- Data for Name: with_query; Type: TABLE DATA; Schema: public; Owner: postgres
--

WITH w AS (SELECT 1) INSERT INTO public.with_query VALUES (1, 'x');
INSERT INTO public.with_query VALUES (2, 'y');


--
-- PostgreSQL database dump complete
--

\unrestrict MyUeRdJ0HnQp0NePsByzZ8q7xMF5URmQnQFd4atGIuOgUyEHWVESnB25rkv3jAP

