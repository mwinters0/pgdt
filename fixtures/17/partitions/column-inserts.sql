--
-- PostgreSQL database dump
--

\restrict OXVXx5mWcJbAviI49rdobjhNpyzq0VqIdtdKZxy8sHATk3x1TckOzGTiltHAU41

-- Dumped from database version 17.12 (Debian 17.12-1.pgdg13+1)
-- Dumped by pg_dump version 17.12 (Debian 17.12-1.pgdg13+1)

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
-- Name: mood; Type: TYPE; Schema: public; Owner: postgres
--

CREATE TYPE public.mood AS ENUM (
    'sad',
    'ok',
    'happy'
);


ALTER TYPE public.mood OWNER TO postgres;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: derived; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.derived (
    one integer GENERATED ALWAYS AS (1) STORED,
    label text GENERATED ALWAYS AS ('x'::text) STORED
);


ALTER TABLE public.derived OWNER TO postgres;

--
-- Name: evt; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.evt (
    id integer,
    region text
)
PARTITION BY LIST (region);


ALTER TABLE public.evt OWNER TO postgres;

--
-- Name: evt_a; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.evt_a (
    id integer,
    region text
);


ALTER TABLE public.evt_a OWNER TO postgres;

--
-- Name: evt_m; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.evt_m (
    note text
);


ALTER TABLE public.evt_m OWNER TO postgres;

--
-- Name: evt_z; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.evt_z (
    id integer,
    region text
);


ALTER TABLE public.evt_z OWNER TO postgres;

--
-- Name: feel; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.feel (
    id integer,
    m public.mood
)
PARTITION BY HASH (m);


ALTER TABLE public.feel OWNER TO postgres;

--
-- Name: feel_a; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.feel_a (
    id integer,
    m public.mood
);


ALTER TABLE public.feel_a OWNER TO postgres;

--
-- Name: feel_m; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.feel_m (
    note text
);


ALTER TABLE public.feel_m OWNER TO postgres;

--
-- Name: feel_z; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.feel_z (
    id integer,
    m public.mood
);


ALTER TABLE public.feel_z OWNER TO postgres;

--
-- Name: hollow; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.hollow (
);


ALTER TABLE public.hollow OWNER TO postgres;

--
-- Name: shuffle; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.shuffle (
    id integer,
    m public.mood,
    note text
)
PARTITION BY HASH (m);


ALTER TABLE public.shuffle OWNER TO postgres;

--
-- Name: shuffle_a; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.shuffle_a (
    id integer,
    m public.mood,
    note text
);


ALTER TABLE public.shuffle_a OWNER TO postgres;

--
-- Name: shuffle_z; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.shuffle_z (
    note text,
    m public.mood,
    id integer
);


ALTER TABLE public.shuffle_z OWNER TO postgres;

--
-- Name: spread; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.spread (
    id integer,
    m public.mood
)
PARTITION BY HASH (m);


ALTER TABLE public.spread OWNER TO postgres;

--
-- Name: spread_a; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.spread_a (
    id integer,
    m public.mood
);


ALTER TABLE public.spread_a OWNER TO postgres;

--
-- Name: spread_z; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.spread_z (
    id integer,
    m public.mood
);


ALTER TABLE public.spread_z OWNER TO postgres;

--
-- Name: swap; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.swap (
    id integer,
    m public.mood,
    a text,
    b text
)
PARTITION BY HASH (m);


ALTER TABLE public.swap OWNER TO postgres;

--
-- Name: swap_a; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.swap_a (
    id integer,
    m public.mood,
    b text,
    a text
);


ALTER TABLE public.swap_a OWNER TO postgres;

--
-- Name: swap_z; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.swap_z (
    id integer,
    m public.mood,
    b text,
    a text
);


ALTER TABLE public.swap_z OWNER TO postgres;

--
-- Name: evt_a; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.evt ATTACH PARTITION public.evt_a FOR VALUES IN ('a');


--
-- Name: evt_z; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.evt ATTACH PARTITION public.evt_z FOR VALUES IN ('z');


--
-- Name: feel_a; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.feel ATTACH PARTITION public.feel_a FOR VALUES WITH (modulus 2, remainder 0);


--
-- Name: feel_z; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.feel ATTACH PARTITION public.feel_z FOR VALUES WITH (modulus 2, remainder 1);


--
-- Name: shuffle_a; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.shuffle ATTACH PARTITION public.shuffle_a FOR VALUES WITH (modulus 2, remainder 0);


--
-- Name: shuffle_z; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.shuffle ATTACH PARTITION public.shuffle_z FOR VALUES WITH (modulus 2, remainder 1);


--
-- Name: spread_a; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.spread ATTACH PARTITION public.spread_a FOR VALUES WITH (modulus 2, remainder 0);


--
-- Name: spread_z; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.spread ATTACH PARTITION public.spread_z FOR VALUES WITH (modulus 2, remainder 1);


--
-- Name: swap_a; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.swap ATTACH PARTITION public.swap_a FOR VALUES WITH (modulus 2, remainder 0);


--
-- Name: swap_z; Type: TABLE ATTACH; Schema: public; Owner: postgres
--

ALTER TABLE ONLY public.swap ATTACH PARTITION public.swap_z FOR VALUES WITH (modulus 2, remainder 1);


--
-- Data for Name: derived; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.derived DEFAULT VALUES;
INSERT INTO public.derived DEFAULT VALUES;


--
-- Data for Name: evt_a; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.evt_a (id, region) VALUES (1, 'a');
INSERT INTO public.evt_a (id, region) VALUES (2, 'a');


--
-- Data for Name: evt_m; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.evt_m (note) VALUES ('unrelated');


--
-- Data for Name: evt_z; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.evt_z (id, region) VALUES (3, 'z');


--
-- Data for Name: feel_a; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.feel

INSERT INTO public.feel (id, m) VALUES (3, 'happy');


--
-- Data for Name: feel_m; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.feel_m (note) VALUES ('unrelated');


--
-- Data for Name: feel_z; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.feel

INSERT INTO public.feel (id, m) VALUES (1, 'sad');
INSERT INTO public.feel (id, m) VALUES (2, 'ok');


--
-- Data for Name: hollow; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.hollow DEFAULT VALUES;
INSERT INTO public.hollow DEFAULT VALUES;
INSERT INTO public.hollow DEFAULT VALUES;


--
-- Data for Name: shuffle_a; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.shuffle

INSERT INTO public.shuffle (id, m, note) VALUES (3, 'happy', 'three');


--
-- Data for Name: shuffle_z; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.shuffle

INSERT INTO public.shuffle (note, m, id) VALUES ('one', 'sad', 1);
INSERT INTO public.shuffle (note, m, id) VALUES ('two', 'ok', 2);


--
-- Data for Name: spread_a; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.spread



--
-- Data for Name: spread_z; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.spread

INSERT INTO public.spread (id, m) VALUES (1, 'sad');


--
-- Data for Name: swap_a; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.swap

INSERT INTO public.swap (id, m, b, a) VALUES (3, 'happy', 'b3', 'a3');


--
-- Data for Name: swap_z; Type: TABLE DATA; Schema: public; Owner: postgres
--

-- load via partition root public.swap

INSERT INTO public.swap (id, m, b, a) VALUES (1, 'sad', 'b1', 'a1');
INSERT INTO public.swap (id, m, b, a) VALUES (2, 'ok', 'b2', 'a2');


--
-- PostgreSQL database dump complete
--

\unrestrict OXVXx5mWcJbAviI49rdobjhNpyzq0VqIdtdKZxy8sHATk3x1TckOzGTiltHAU41

