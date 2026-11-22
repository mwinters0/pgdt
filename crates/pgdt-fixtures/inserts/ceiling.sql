--
-- Hand-edited `pg_dump --inserts` output of PostgreSQL 18.6, not a generated
-- fixture: each table's values are rewritten in the forms between the floor
-- and the ceiling of docs/design/roadmap-P8-inserts.md, "Which statements are
-- read" -- dollar quotes, `E''` and `U&''` strings, `X''` bits, a leading
-- `+`, `_` separators, comments inside and after a statement. Restored by
-- that server, it reads as ceiling.copy.sql, its own `COPY` dump of the
-- restore.
--

--
-- PostgreSQL database dump
--

\restrict WdhQkCdsqTY3xJEYdgP9P7dwa65fRmZ2vfaXuxrnvJ1Qej45TsT0049Aq5vloDU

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

INSERT INTO public.bit_hex VALUES (1, X'1F');
INSERT INTO public.bit_hex VALUES (2, B'1010');


--
-- Data for Name: commented; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.commented /* a block comment; with a semicolon */ VALUES (1, 'one'); -- a comment after the statement
INSERT INTO public.commented VALUES -- a comment inside the statement (
	(2, 'two');


--
-- Data for Name: dollar; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.dollar VALUES (1, $$it's$$);
INSERT INTO public.dollar VALUES (2, $tag$a $ sign and a 'quote'$tag$);
INSERT INTO public.dollar VALUES (3, $_1$tagged; with (parens)$_1$);


--
-- Data for Name: escape_string; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.escape_string VALUES (1, E'a\nb');
INSERT INTO public.escape_string VALUES (2, E'back\\slash');
INSERT INTO public.escape_string VALUES (3, E'\x41');
INSERT INTO public.escape_string VALUES (4, E'\u00e9');


--
-- Data for Name: multiline; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.multiline VALUES (1, 'first line
second; line (with parens)
');
INSERT INTO public.multiline VALUES (2, '
');


--
-- Data for Name: signed; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.signed VALUES (1, +1, +1.5e+3);
INSERT INTO public.signed VALUES (2, +1.5, -2.5E-1);


--
-- Data for Name: underscored; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.underscored VALUES (1_000_000, 1_000.000_1);
INSERT INTO public.underscored VALUES (2, 0);


--
-- Data for Name: unicode_escape; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.unicode_escape VALUES (1, U&'d\0061t\+000061');
INSERT INTO public.unicode_escape VALUES (2, U&'caf\00e9');
INSERT INTO public.unicode_escape VALUES (3, U&'d!0021a' UESCAPE '!');


--
-- PostgreSQL database dump complete
--

\unrestrict WdhQkCdsqTY3xJEYdgP9P7dwa65fRmZ2vfaXuxrnvJ1Qej45TsT0049Aq5vloDU

