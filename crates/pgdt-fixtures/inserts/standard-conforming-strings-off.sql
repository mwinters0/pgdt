--
-- `pg_dump --inserts` output of PostgreSQL 18.6 over a database set to
-- `standard_conforming_strings = off`, each backslash doubled and no `E`
-- written (I50), but for its first row's `E''`, edited in by hand. Restored
-- by that server, it reads as standard-conforming-strings-off.copy.sql.
--

--
-- PostgreSQL database dump
--

\restrict zEpPAM2poE4uClIOY08DsMckEThbQyhTtyERC7yLO3A06mlK6H5XP6Q0daPFzhI

-- Dumped from database version 18.6 (Debian 18.6-1.pgdg13+2)
-- Dumped by pg_dump version 18.6 (Debian 18.6-1.pgdg13+2)

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = off;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET escape_string_warning = off;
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

INSERT INTO public.backslashes VALUES (1, E'back\\slash', 'plain');
INSERT INTO public.backslashes VALUES (2, '\\', 'it''s');
INSERT INTO public.backslashes VALUES (3, 'two\\\\ and a quote ''', NULL);
INSERT INTO public.backslashes VALUES (4, 'line
break\\', '	');


--
-- PostgreSQL database dump complete
--

\unrestrict zEpPAM2poE4uClIOY08DsMckEThbQyhTtyERC7yLO3A06mlK6H5XP6Q0daPFzhI

