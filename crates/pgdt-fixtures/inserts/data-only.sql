--
-- `pg_dump --data-only --inserts` output of PostgreSQL 18.6, unedited: no
-- DDL and no column list, so a run's columns are `column1` ... `columnN`
-- (docs/design/roadmap-P8-inserts.md, "Which columns a run has").
-- data-only.copy.sql is the same tables' `COPY` dump.
--

--
-- PostgreSQL database dump
--

\restrict gjjmpmffjkKkNv2zfFiOceQx8CU5Z00MiwncccBOa5OCoSP9QIppIkMTUnh5CWg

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

INSERT INTO public.escape_string VALUES (1, 'a
b');
INSERT INTO public.escape_string VALUES (2, 'back\slash');
INSERT INTO public.escape_string VALUES (3, 'A');
INSERT INTO public.escape_string VALUES (4, 'é');


--
-- Data for Name: signed; Type: TABLE DATA; Schema: public; Owner: postgres
--

INSERT INTO public.signed VALUES (1, 1, 1500);
INSERT INTO public.signed VALUES (2, 1.5, -0.25);


--
-- PostgreSQL database dump complete
--

\unrestrict gjjmpmffjkKkNv2zfFiOceQx8CU5Z00MiwncccBOa5OCoSP9QIppIkMTUnh5CWg

