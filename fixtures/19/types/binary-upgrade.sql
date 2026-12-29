--
-- PostgreSQL database dump
--

\restrict Vr4arE06bu7IZmPJcpa0fdhR6zifDPgzPd7E6hJwzKVZ0hSd1RILWdBSNLUyLq6

-- Dumped from database version 19.0 (Debian 19.0-2.pgdg13+1)
-- Dumped by pg_dump version 19.0 (Debian 19.0-2.pgdg13+1)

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
-- Name: c_collation; Type: COLLATION; Schema: public; Owner: postgres
--

CREATE COLLATION public.c_collation (provider = libc, locale = 'C');


ALTER COLLATION public.c_collation OWNER TO postgres;

--
-- Name: nd_collation; Type: COLLATION; Schema: public; Owner: postgres
--

CREATE COLLATION public.nd_collation (provider = icu, deterministic = false, locale = 'und', version = '153.128');


ALTER COLLATION public.nd_collation OWNER TO postgres;

--
-- Name: intarr; Type: DOMAIN; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18265'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18264'::pg_catalog.oid);

CREATE DOMAIN public.intarr AS integer[];


ALTER DOMAIN public.intarr OWNER TO postgres;

--
-- Name: arr_holder; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18268'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18267'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18266'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/7702158,0/7702158}'::pg_catalog.pg_lsn[]);

CREATE TYPE public.arr_holder AS (
	label text,
	arr public.intarr[]
);


ALTER TYPE public.arr_holder OWNER TO postgres;

--
-- Name: base_domain; Type: DOMAIN; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18002'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18001'::pg_catalog.oid);

CREATE DOMAIN public.base_domain AS integer;


ALTER DOMAIN public.base_domain OWNER TO postgres;

--
-- Name: box_domain; Type: DOMAIN; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18211'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18210'::pg_catalog.oid);

CREATE DOMAIN public.box_domain AS box;


ALTER DOMAIN public.box_domain OWNER TO postgres;

--
-- Name: point2d; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18166'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18165'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18164'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76D8238,0/76D8238}'::pg_catalog.pg_lsn[]);

CREATE TYPE public.point2d AS (
	x integer,
	y text
);


ALTER TYPE public.point2d OWNER TO postgres;

--
-- Name: boxed_point; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18273'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18272'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18271'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/77032E0,0/77032E0}'::pg_catalog.pg_lsn[]);

CREATE TYPE public.boxed_point AS (
	label text,
	pt public.point2d
);


ALTER TYPE public.boxed_point OWNER TO postgres;

--
-- Name: collated_pair; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18104'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18103'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18102'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76B7FE0,0/76B7FE0}'::pg_catalog.pg_lsn[]);

CREATE TYPE public.collated_pair AS (
	plain text,
	c text COLLATE pg_catalog."C"
);


ALTER TYPE public.collated_pair OWNER TO postgres;

--
-- Name: dated; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18294'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18293'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18292'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/770FE58,0/770FE58}'::pg_catalog.pg_lsn[]);

CREATE TYPE public.dated AS (
	label text,
	d date
);


ALTER TYPE public.dated OWNER TO postgres;

--
-- Name: derived_domain; Type: DOMAIN; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18004'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18003'::pg_catalog.oid);

CREATE DOMAIN public.derived_domain AS public.base_domain NOT NULL;


ALTER DOMAIN public.derived_domain OWNER TO postgres;

--
-- Name: empty_comp; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18172'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18171'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18170'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{}'::pg_catalog.pg_lsn[]);

CREATE TYPE public.empty_comp AS (
);


ALTER TYPE public.empty_comp OWNER TO postgres;

--
-- Name: empty_enum; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18000'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('17999'::pg_catalog.oid);

CREATE TYPE public.empty_enum AS ENUM (
);


ALTER TYPE public.empty_enum OWNER TO postgres;

--
-- Name: mood; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('17986'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('17985'::pg_catalog.oid);

CREATE TYPE public.mood AS ENUM (
);

-- For binary upgrade, must preserve pg_enum oids
SELECT pg_catalog.binary_upgrade_set_next_pg_enum_oid('17988'::pg_catalog.oid);
ALTER TYPE public.mood ADD VALUE 'sad';

SELECT pg_catalog.binary_upgrade_set_next_pg_enum_oid('17990'::pg_catalog.oid);
ALTER TYPE public.mood ADD VALUE 'ok';

SELECT pg_catalog.binary_upgrade_set_next_pg_enum_oid('17992'::pg_catalog.oid);
ALTER TYPE public.mood ADD VALUE 'happy';

SELECT pg_catalog.binary_upgrade_set_next_pg_enum_oid('17994'::pg_catalog.oid);
ALTER TYPE public.mood ADD VALUE 'has space';

SELECT pg_catalog.binary_upgrade_set_next_pg_enum_oid('17996'::pg_catalog.oid);
ALTER TYPE public.mood ADD VALUE 'has,comma';

SELECT pg_catalog.binary_upgrade_set_next_pg_enum_oid('17998'::pg_catalog.oid);
ALTER TYPE public.mood ADD VALUE 'has''quote';



ALTER TYPE public.mood OWNER TO postgres;

--
-- Name: mybase; Type: SHELL TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18198'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18201'::pg_catalog.oid);

CREATE TYPE public.mybase;


--
-- Name: mybase_in(cstring); Type: FUNCTION; Schema: public; Owner: postgres
--

CREATE FUNCTION public.mybase_in(cstring) RETURNS public.mybase
    LANGUAGE internal IMMUTABLE STRICT
    AS $$textin$$;


ALTER FUNCTION public.mybase_in(cstring) OWNER TO postgres;

--
-- Name: mybase_out(public.mybase); Type: FUNCTION; Schema: public; Owner: postgres
--

CREATE FUNCTION public.mybase_out(public.mybase) RETURNS cstring
    LANGUAGE internal IMMUTABLE STRICT
    AS $$textout$$;


ALTER FUNCTION public.mybase_out(public.mybase) OWNER TO postgres;

--
-- Name: mybase; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18198'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18201'::pg_catalog.oid);

CREATE TYPE public.mybase (
    INTERNALLENGTH = variable,
    INPUT = public.mybase_in,
    OUTPUT = public.mybase_out,
    ALIGNMENT = int4,
    STORAGE = extended
);


ALTER TYPE public.mybase OWNER TO postgres;

--
-- Name: myrange; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18223'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18220'::pg_catalog.oid);


-- For binary upgrade, must preserve multirange pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_multirange_pg_type_oid('18221'::pg_catalog.oid);


-- For binary upgrade, must preserve multirange pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_multirange_array_pg_type_oid('18222'::pg_catalog.oid);

CREATE TYPE public.myrange AS RANGE (
    subtype = double precision,
    multirange_type_name = public.myrange_multi
);


ALTER TYPE public.myrange OWNER TO postgres;

--
-- Name: pointdom; Type: DOMAIN; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18270'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18269'::pg_catalog.oid);

CREATE DOMAIN public.pointdom AS public.point2d;


ALTER DOMAIN public.pointdom OWNER TO postgres;

--
-- Name: rangedom; Type: DOMAIN; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18275'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18274'::pg_catalog.oid);

CREATE DOMAIN public.rangedom AS public.myrange;


ALTER DOMAIN public.rangedom OWNER TO postgres;

--
-- Name: shellonly; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18197'::pg_catalog.oid);

CREATE TYPE public.shellonly;


ALTER TYPE public.shellonly OWNER TO postgres;

--
-- Name: tagged; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18169'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18168'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18167'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76D8FD8,0/76D8FD8}'::pg_catalog.pg_lsn[]);

CREATE TYPE public.tagged AS (
	label text,
	tags text[]
);


ALTER TYPE public.tagged OWNER TO postgres;

--
-- Name: text_c; Type: DOMAIN; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18101'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18100'::pg_catalog.oid);

CREATE DOMAIN public.text_c AS text COLLATE pg_catalog."C";


ALTER DOMAIN public.text_c OWNER TO postgres;

--
-- Name: textrange; Type: TYPE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18241'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18238'::pg_catalog.oid);


-- For binary upgrade, must preserve multirange pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_multirange_pg_type_oid('18239'::pg_catalog.oid);


-- For binary upgrade, must preserve multirange pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_multirange_array_pg_type_oid('18240'::pg_catalog.oid);

CREATE TYPE public.textrange AS RANGE (
    subtype = text,
    multirange_type_name = public.textmultirange,
    collation = pg_catalog."C"
);


ALTER TYPE public.textrange OWNER TO postgres;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: t_array; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18142'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18141'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76CBAC8,0/76CBAC8,0/76CBAC8,0/76CBAC8,0/76CBAC8,0/76CBAC8}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18140'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18140'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18144'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18144'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18145'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18145'::pg_catalog.oid);

CREATE TABLE public.t_array (
    id integer NOT NULL,
    v_empty integer[],
    v_with_null integer[],
    v_null_array integer[],
    v_text_special text[],
    v_enum_array public.mood[]
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1677', relminmxid = '1'
WHERE oid = 'public.t_array'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1677', relminmxid = '1'
WHERE oid = '18144';


ALTER TABLE public.t_array OWNER TO postgres;

--
-- Name: t_array_shape; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18150'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18149'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76CFE28,0/76CFE28,0/76CFE28,0/76CFE28}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18148'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18148'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18152'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18152'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18153'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18153'::pg_catalog.oid);

CREATE TABLE public.t_array_shape (
    id integer NOT NULL,
    v_multidim integer[],
    v_mixed_dim integer[],
    v_lbound integer[]
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1679', relminmxid = '1'
WHERE oid = 'public.t_array_shape'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1679', relminmxid = '1'
WHERE oid = '18152';


ALTER TABLE public.t_array_shape OWNER TO postgres;

--
-- Name: t_array_spelling; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18158'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18157'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76D4030,0/76D4030,0/76D4030,0/76D4030,0/76D4030}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18156'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18156'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18160'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18160'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18161'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18161'::pg_catalog.oid);

CREATE TABLE public.t_array_spelling (
    id integer NOT NULL,
    v_bounded integer[],
    v_bounded_2d integer[],
    v_array_kw integer[],
    v_array_kw_n integer[]
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1681', relminmxid = '1'
WHERE oid = 'public.t_array_spelling'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1681', relminmxid = '1'
WHERE oid = '18160';


ALTER TABLE public.t_array_spelling OWNER TO postgres;

--
-- Name: t_base_type; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18204'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18203'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76E7A10,0/76E7A10,0/76E7A10}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18202'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18202'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18206'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18206'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18207'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18207'::pg_catalog.oid);

CREATE TABLE public.t_base_type (
    id integer NOT NULL,
    v_mybase public.mybase,
    v_mybase_array public.mybase[]
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1697', relminmxid = '1'
WHERE oid = 'public.t_base_type'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1697', relminmxid = '1'
WHERE oid = '18206';


ALTER TABLE public.t_base_type OWNER TO postgres;

--
-- Name: t_bit; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18072'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18071'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76A8998,0/76A8998,0/76A8998,0/76A8998,0/76A8998,0/76A8998}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18070'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18070'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18074'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18074'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18075'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18075'::pg_catalog.oid);

CREATE TABLE public.t_bit (
    id integer NOT NULL,
    v_bit bit(1),
    v_bit3 bit(3),
    v_varbit bit varying,
    v_varbit5 bit varying(5),
    v_bit_any "bit"
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1657', relminmxid = '1'
WHERE oid = 'public.t_bit'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1657', relminmxid = '1'
WHERE oid = '18074';


ALTER TABLE public.t_bit OWNER TO postgres;

--
-- Name: t_bytea; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18080'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18079'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76AD980,0/76AD980}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18078'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18078'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18082'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18082'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18083'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18083'::pg_catalog.oid);

CREATE TABLE public.t_bytea (
    id integer NOT NULL,
    v_bytea bytea
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1659', relminmxid = '1'
WHERE oid = 'public.t_bytea'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1659', relminmxid = '1'
WHERE oid = '18082';


ALTER TABLE public.t_bytea OWNER TO postgres;

--
-- Name: t_collate; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18109'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18108'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08,0/76B8F08}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18107'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18107'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18114'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18114'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18115'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18115'::pg_catalog.oid);

CREATE TABLE public.t_collate (
    id integer NOT NULL,
    v_text_c text COLLATE pg_catalog."C",
    v_text_locale text COLLATE pg_catalog."en_US.utf8",
    v_text_ucs text COLLATE pg_catalog.ucs_basic,
    v_name name,
    v_domain_c public.text_c,
    v_pair public.collated_pair,
    v_text_def text DEFAULT 'x'::text COLLATE pg_catalog."C",
    v_user text COLLATE public.c_collation,
    v_nd text COLLATE public.nd_collation,
    v_src text,
    v_gen_nn text GENERATED ALWAYS AS (upper(COALESCE(v_src, ''::text))) STORED NOT NULL COLLATE pg_catalog."C"
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1669', relminmxid = '1'
WHERE oid = 'public.t_collate'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1669', relminmxid = '1'
WHERE oid = '18114';


ALTER TABLE public.t_collate OWNER TO postgres;

--
-- Name: t_composite; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18175'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18174'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76DA248,0/76DA248,0/76DA248,0/76DA248,0/76DA248}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18173'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18173'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18177'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18177'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18178'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18178'::pg_catalog.oid);

CREATE TABLE public.t_composite (
    id integer NOT NULL,
    v_point public.point2d,
    v_points public.point2d[],
    v_tagged public.tagged,
    v_empty_comp public.empty_comp
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1686', relminmxid = '1'
WHERE oid = 'public.t_composite'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1686', relminmxid = '1'
WHERE oid = '18177';


ALTER TABLE public.t_composite OWNER TO postgres;

--
-- Name: t_composite_matrix; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18183'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18182'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76DE7C8,0/76DE7C8}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18181'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18181'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18185'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18185'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18186'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18186'::pg_catalog.oid);

CREATE TABLE public.t_composite_matrix (
    id integer NOT NULL,
    v_tagged public.tagged
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1688', relminmxid = '1'
WHERE oid = 'public.t_composite_matrix'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1688', relminmxid = '1'
WHERE oid = '18185';


ALTER TABLE public.t_composite_matrix OWNER TO postgres;

--
-- Name: t_date; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18040'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18039'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/769A970,0/769A970}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18038'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18038'::pg_catalog.oid);

CREATE TABLE public.t_date (
    id integer NOT NULL,
    v_date date
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1647', relminmxid = '1'
WHERE oid = 'public.t_date'::pg_catalog.regclass;


ALTER TABLE public.t_date OWNER TO postgres;

--
-- Name: t_delimiter; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18214'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18213'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76ED090,0/76ED090,0/76ED090}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18212'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18212'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18216'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18216'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18217'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18217'::pg_catalog.oid);

CREATE TABLE public.t_delimiter (
    id integer NOT NULL,
    v_box_domain public.box_domain,
    v_box_domain_array public.box_domain[]
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1700', relminmxid = '1'
WHERE oid = 'public.t_delimiter'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1700', relminmxid = '1'
WHERE oid = '18216';


ALTER TABLE public.t_delimiter OWNER TO postgres;

--
-- Name: t_enum_domain; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18136'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18135'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76C8268,0/76C8268,0/76C8268,0/76C8268}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18134'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18134'::pg_catalog.oid);

CREATE TABLE public.t_enum_domain (
    id integer NOT NULL,
    v_mood public.mood,
    v_domain public.derived_domain,
    v_empty_enum public.empty_enum
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1675', relminmxid = '1'
WHERE oid = 'public.t_enum_domain'::pg_catalog.regclass;


ALTER TABLE public.t_enum_domain OWNER TO postgres;

--
-- Name: t_extremes; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18286'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18285'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180,0/7709180}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18284'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18284'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18288'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18288'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18289'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18289'::pg_catalog.oid);

CREATE TABLE public.t_extremes (
    id integer NOT NULL,
    v_smallint smallint,
    v_integer integer,
    v_bigint bigint,
    v_oid oid,
    v_boolean boolean,
    v_real real,
    v_double double precision,
    v_numeric38 numeric(38,0),
    v_numeric76 numeric(76,0),
    v_date date,
    v_ts timestamp without time zone,
    v_tstz timestamp with time zone,
    v_time time without time zone,
    v_interval interval,
    v_uuid uuid,
    v_bytea bytea,
    v_int2vector int2vector
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1717', relminmxid = '1'
WHERE oid = 'public.t_extremes'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1717', relminmxid = '1'
WHERE oid = '18288';


ALTER TABLE public.t_extremes OWNER TO postgres;

--
-- Name: t_extremes_nested; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18297'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18296'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/7710890,0/7710890,0/7710890,0/7710890,0/7710890}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18295'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18295'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18299'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18299'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18300'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18300'::pg_catalog.oid);

CREATE TABLE public.t_extremes_nested (
    id integer NOT NULL,
    v_date_array date[],
    v_daterange daterange,
    v_dated public.dated,
    v_interval_array interval[]
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1726', relminmxid = '1'
WHERE oid = 'public.t_extremes_nested'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1726', relminmxid = '1'
WHERE oid = '18299';


ALTER TABLE public.t_extremes_nested OWNER TO postgres;

--
-- Name: t_float; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18034'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18033'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/7698250,0/7698250,0/7698250}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18032'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18032'::pg_catalog.oid);

CREATE TABLE public.t_float (
    id integer NOT NULL,
    v_real real,
    v_double double precision
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1645', relminmxid = '1'
WHERE oid = 'public.t_float'::pg_catalog.regclass;


ALTER TABLE public.t_float OWNER TO postgres;

--
-- Name: t_int; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18008'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18007'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/768D030,0/768D030,0/768D030,0/768D030}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18006'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18006'::pg_catalog.oid);

CREATE TABLE public.t_int (
    id integer NOT NULL,
    v_smallint smallint,
    v_integer integer,
    v_bigint bigint
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1637', relminmxid = '1'
WHERE oid = 'public.t_int'::pg_catalog.regclass;


ALTER TABLE public.t_int OWNER TO postgres;

--
-- Name: t_int2vector; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18020'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18019'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/7691AF0,0/7691AF0}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18018'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18018'::pg_catalog.oid);

CREATE TABLE public.t_int2vector (
    id integer NOT NULL,
    v_vec int2vector
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1641', relminmxid = '1'
WHERE oid = 'public.t_int2vector'::pg_catalog.regclass;


ALTER TABLE public.t_int2vector OWNER TO postgres;

--
-- Name: t_interval; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18058'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18057'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76A20E0,0/76A20E0}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18056'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18056'::pg_catalog.oid);

CREATE TABLE public.t_interval (
    id integer NOT NULL,
    v_interval interval
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1653', relminmxid = '1'
WHERE oid = 'public.t_interval'::pg_catalog.regclass;


ALTER TABLE public.t_interval OWNER TO postgres;

--
-- Name: t_json; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18120'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18119'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76C0328,0/76C0328,0/76C0328}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18118'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18118'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18122'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18122'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18123'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18123'::pg_catalog.oid);

CREATE TABLE public.t_json (
    id integer NOT NULL,
    v_json json,
    v_jsonb jsonb
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1671', relminmxid = '1'
WHERE oid = 'public.t_json'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1671', relminmxid = '1'
WHERE oid = '18122';


ALTER TABLE public.t_json OWNER TO postgres;

--
-- Name: t_multirange; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18258'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18257'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76FDC50,0/76FDC50,0/76FDC50}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18256'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18256'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18260'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18260'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18261'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18261'::pg_catalog.oid);

CREATE TABLE public.t_multirange (
    id integer NOT NULL,
    v_int4multirange int4multirange,
    v_myrange_multi public.myrange_multi
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1708', relminmxid = '1'
WHERE oid = 'public.t_multirange'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1708', relminmxid = '1'
WHERE oid = '18260';


ALTER TABLE public.t_multirange OWNER TO postgres;

--
-- Name: t_nested_array; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18278'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18277'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/77043D0,0/77043D0,0/77043D0,0/77043D0,0/77043D0,0/77043D0,0/77043D0,0/77043D0}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18276'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18276'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18280'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18280'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18281'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18281'::pg_catalog.oid);

CREATE TABLE public.t_nested_array (
    id integer NOT NULL,
    v_nested_array public.intarr[],
    v_arr_holder public.arr_holder,
    v_pointdom public.pointdom,
    v_pointdom_array public.pointdom[],
    v_boxed_point public.boxed_point,
    v_myrange_array public.myrange[],
    v_rangedom public.rangedom
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1715', relminmxid = '1'
WHERE oid = 'public.t_nested_array'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1715', relminmxid = '1'
WHERE oid = '18280';


ALTER TABLE public.t_nested_array OWNER TO postgres;

--
-- Name: t_net; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18128'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18127'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76C4158,0/76C4158,0/76C4158,0/76C4158,0/76C4158}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18126'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18126'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18130'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18130'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18131'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18131'::pg_catalog.oid);

CREATE TABLE public.t_net (
    id integer NOT NULL,
    v_inet inet,
    v_cidr cidr,
    v_macaddr macaddr,
    v_macaddr8 macaddr8
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1673', relminmxid = '1'
WHERE oid = 'public.t_net'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1673', relminmxid = '1'
WHERE oid = '18130';


ALTER TABLE public.t_net OWNER TO postgres;

--
-- Name: t_numeric; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18026'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18025'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/7693FB8,0/7693FB8,0/7693FB8,0/7693FB8,0/7693FB8}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18024'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18024'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18028'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18028'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18029'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18029'::pg_catalog.oid);

CREATE TABLE public.t_numeric (
    id integer NOT NULL,
    v_typed numeric(38,10),
    v_typed39 numeric(39,10),
    v_small numeric(10,2),
    v_untyped numeric
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1643', relminmxid = '1'
WHERE oid = 'public.t_numeric'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1643', relminmxid = '1'
WHERE oid = '18028';


ALTER TABLE public.t_numeric OWNER TO postgres;

--
-- Name: t_oid; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18014'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18013'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/768F6B0,0/768F6B0}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18012'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18012'::pg_catalog.oid);

CREATE TABLE public.t_oid (
    id integer NOT NULL,
    v_oid oid
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1639', relminmxid = '1'
WHERE oid = 'public.t_oid'::pg_catalog.regclass;


ALTER TABLE public.t_oid OWNER TO postgres;

--
-- Name: t_range; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18191'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18190'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76E2AD8,0/76E2AD8}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18189'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18189'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18193'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18193'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18194'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18194'::pg_catalog.oid);

CREATE TABLE public.t_range (
    id integer NOT NULL,
    v_range int4range
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1690', relminmxid = '1'
WHERE oid = 'public.t_range'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1690', relminmxid = '1'
WHERE oid = '18193';


ALTER TABLE public.t_range OWNER TO postgres;

--
-- Name: t_text; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18094'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18093'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76B3A90,0/76B3A90,0/76B3A90,0/76B3A90}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18092'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18092'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18096'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18096'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18097'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18097'::pg_catalog.oid);

CREATE TABLE public.t_text (
    id integer NOT NULL,
    v_text text,
    v_varchar character varying(10),
    v_char character(10)
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1663', relminmxid = '1'
WHERE oid = 'public.t_text'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1663', relminmxid = '1'
WHERE oid = '18096';


ALTER TABLE public.t_text OWNER TO postgres;

--
-- Name: t_text_range; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18250'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18249'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76F9B68,0/76F9B68}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18248'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18248'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18252'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18252'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18253'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18253'::pg_catalog.oid);

CREATE TABLE public.t_text_range (
    id integer NOT NULL,
    v_textrange public.textrange
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1706', relminmxid = '1'
WHERE oid = 'public.t_text_range'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1706', relminmxid = '1'
WHERE oid = '18252';


ALTER TABLE public.t_text_range OWNER TO postgres;

--
-- Name: t_time; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18052'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18051'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/769F938,0/769F938,0/769F938}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18050'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18050'::pg_catalog.oid);

CREATE TABLE public.t_time (
    id integer NOT NULL,
    v_time time without time zone,
    v_timetz time with time zone
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1651', relminmxid = '1'
WHERE oid = 'public.t_time'::pg_catalog.regclass;


ALTER TABLE public.t_time OWNER TO postgres;

--
-- Name: t_timestamp; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18046'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18045'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/769CEA0,0/769CEA0,0/769CEA0}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18044'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18044'::pg_catalog.oid);

CREATE TABLE public.t_timestamp (
    id integer NOT NULL,
    v_ts timestamp without time zone,
    v_tstz timestamp with time zone
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1649', relminmxid = '1'
WHERE oid = 'public.t_timestamp'::pg_catalog.regclass;


ALTER TABLE public.t_timestamp OWNER TO postgres;

--
-- Name: t_type_spelling; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18064'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18063'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76A4578,0/76A4578,0/76A4578,0/76A4578,0/76A4578,0/76A4578,0/76A4578,0/76A4578}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18062'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18062'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18066'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18066'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18067'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18067'::pg_catalog.oid);

CREATE TABLE public.t_type_spelling (
    id integer NOT NULL,
    v_ts3 timestamp(3) without time zone,
    v_tstz0 timestamp(0) with time zone,
    v_time3 time(3) without time zone,
    v_timetz2 time(2) with time zone,
    v_ym interval year to month,
    v_ds2 interval day to second(2),
    v_bpchar bpchar
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1655', relminmxid = '1'
WHERE oid = 'public.t_type_spelling'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1655', relminmxid = '1'
WHERE oid = '18066';


ALTER TABLE public.t_type_spelling OWNER TO postgres;

--
-- Name: t_user_range; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18232'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18231'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76F3698,0/76F3698}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18230'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18230'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18234'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18234'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18235'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18235'::pg_catalog.oid);

CREATE TABLE public.t_user_range (
    id integer NOT NULL,
    v_myrange public.myrange
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1703', relminmxid = '1'
WHERE oid = 'public.t_user_range'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1703', relminmxid = '1'
WHERE oid = '18234';


ALTER TABLE public.t_user_range OWNER TO postgres;

--
-- Name: t_uuid; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18088'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18087'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/76B1748,0/76B1748}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18086'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18086'::pg_catalog.oid);

CREATE TABLE public.t_uuid (
    id integer NOT NULL,
    v_uuid uuid
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1661', relminmxid = '1'
WHERE oid = 'public.t_uuid'::pg_catalog.regclass;


ALTER TABLE public.t_uuid OWNER TO postgres;

--
-- Name: t_v18_columns; Type: TABLE; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_type oid
SELECT pg_catalog.binary_upgrade_set_next_pg_type_oid('18305'::pg_catalog.oid);


-- For binary upgrade, must preserve pg_type array oid
SELECT pg_catalog.binary_upgrade_set_next_array_pg_type_oid('18304'::pg_catalog.oid);


-- For binary upgrade, must preserve the attribute versions
SELECT pg_catalog.binary_upgrade_set_next_attribute_versions('{0/7714B80,0/7714B80,0/7714B80,0/7714B80,0/7714B80,0/7714B80}'::pg_catalog.pg_lsn[]);


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_heap_pg_class_oid('18303'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_heap_relfilenode('18303'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_pg_class_oid('18311'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_toast_relfilenode('18311'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18312'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18312'::pg_catalog.oid);

CREATE TABLE public.t_v18_columns (
    id integer NOT NULL,
    v_named text CONSTRAINT t_v18_named_present NOT NULL COLLATE pg_catalog."C",
    v_no_inherit text NOT NULL NO INHERIT COLLATE pg_catalog."C",
    v_virtual text GENERATED ALWAYS AS (upper(v_named)) COLLATE pg_catalog."C",
    v_virtual_len integer GENERATED ALWAYS AS (length(v_no_inherit)),
    v_after date
);

-- For binary upgrade, set heap's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1728', relminmxid = '1'
WHERE oid = 'public.t_v18_columns'::pg_catalog.regclass;

-- For binary upgrade, set toast's relfrozenxid and relminmxid
UPDATE pg_catalog.pg_class
SET relfrozenxid = '1728', relminmxid = '1'
WHERE oid = '18311';


ALTER TABLE public.t_v18_columns OWNER TO postgres;

--
-- Name: CONSTRAINT t_v18_named_present ON t_v18_columns; Type: COMMENT; Schema: public; Owner: postgres
--

COMMENT ON CONSTRAINT t_v18_named_present ON public.t_v18_columns IS 'a named not-null constraint';


--
-- Data for Name: pg_shdepend; Type: TABLE DATA; Schema: pg_catalog; Owner: postgres
--

COPY pg_catalog.pg_shdepend (dbid, classid, objid, objsubid, refclassid, refobjid, deptype) FROM stdin;
\.


--
-- Data for Name: t_array; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_array (id, v_empty, v_with_null, v_null_array, v_text_special, v_enum_array) FROM stdin;
1	{}	{NULL}	\N	{"a,b","c{d}","e\\"f","g\\\\h"}	{sad,"has space","has,comma",has'quote}
2	{1,2,3}	{1,NULL,3}	{1,2}	{NULL,plain}	{NULL,ok}
\.


--
-- Data for Name: t_array_shape; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_array_shape (id, v_multidim, v_mixed_dim, v_lbound) FROM stdin;
1	{{1,2},{3,4}}	{1,2}	[0:2]={7,8,9}
2	\N	{{1,2},{3,4}}	[-1:0]={10,11}
3	{{5,6},{7,8}}	\N	\N
\.


--
-- Data for Name: t_array_spelling; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_array_spelling (id, v_bounded, v_bounded_2d, v_array_kw, v_array_kw_n) FROM stdin;
1	{1,2,3,4}	{5,6}	{7,8}	{9}
2	{}	\N	{NULL,10}	{}
3	\N	\N	\N	\N
\.


--
-- Data for Name: t_base_type; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_base_type (id, v_mybase, v_mybase_array) FROM stdin;
1	hello	{hello,"a,b"}
2	\N	\N
\.


--
-- Data for Name: t_bit; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_bit (id, v_bit, v_bit3, v_varbit, v_varbit5, v_bit_any) FROM stdin;
1	1	101		10101	1100110011
2	0	000	1010101010101010101010101010101010101010	1	1
3	\N	\N	\N	\N	\N
\.


--
-- Data for Name: t_bytea; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_bytea (id, v_bytea) FROM stdin;
1	\\x
2	\N
3	\\xdeadbeef00ff
4	\\x5c6261636b736c617368
\.


--
-- Data for Name: t_collate; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_collate (id, v_text_c, v_text_locale, v_text_ucs, v_name, v_domain_c, v_pair, v_text_def, v_user, v_nd, v_src) FROM stdin;
1	A	A	A	A	A	(A,A)	A	A	A	A
2	a	a	a	a	a	(a,a)	a	a	a	a
3	B	B	B	B	B	(B,B)	B	B	B	B
4	é	é	é	é	é	(é,é)	é	é	é	é
5	f	f	f	f	f	(f,f)	f	f	f	f
6	_x	_x	_x	_x	_x	(_x,_x)	_x	_x	_x	_x
7	ax	ax	ax	ax	ax	(ax,ax)	ax	ax	ax	ax
8						("","")				
9	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N
\.


--
-- Data for Name: t_composite; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_composite (id, v_point, v_points, v_tagged, v_empty_comp) FROM stdin;
1	(1,"a,b""c")	{"(1,\\"a,b\\"\\"c\\")","(2,plain)"}	("a,b","{""x\\\\""y"",""p q"",NULL}")	()
2	\N	\N	\N	\N
3	(,"")	{NULL,"(3,)"}	("",{})	()
\.


--
-- Data for Name: t_composite_matrix; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_composite_matrix (id, v_tagged) FROM stdin;
1	(a,"{x,y}")
2	(b,{p})
3	\N
4	(c,"{q,NULL}")
5	(d,{})
6	(m,"{{a,b},{c,d}}")
7	(e,{r})
8	\N
9	(f,"{s,t}")
10	(g,{u})
11	(h,)
\.


--
-- Data for Name: t_date; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_date (id, v_date) FROM stdin;
1	infinity
2	-infinity
3	0001-01-01
4	9999-12-31
5	0044-01-01 BC
6	10000-01-01
7	\N
\.


--
-- Data for Name: t_delimiter; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_delimiter (id, v_box_domain, v_box_domain_array) FROM stdin;
1	(1,1),(0,0)	{(1,1),(0,0);(3,3),(2,2)}
2	\N	\N
\.


--
-- Data for Name: t_enum_domain; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_enum_domain (id, v_mood, v_domain, v_empty_enum) FROM stdin;
1	sad	5	\N
2	has space	0	\N
3	has,comma	-5	\N
4	has'quote	100	\N
\.


--
-- Data for Name: t_extremes; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_extremes (id, v_smallint, v_integer, v_bigint, v_oid, v_boolean, v_real, v_double, v_numeric38, v_numeric76, v_date, v_ts, v_tstz, v_time, v_interval, v_uuid, v_bytea, v_int2vector) FROM stdin;
1	-32768	-2147483648	-9223372036854775808	0	f	-3.4028235e+38	-1.7976931348623157e+308	-99999999999999999999999999999999999999	-9999999999999999999999999999999999999999999999999999999999999999999999999999	4714-11-24 BC	4714-11-24 00:00:00 BC	4714-11-24 00:00:00+00 BC	00:00:00	-178956970 years -8 mons	00000000-0000-0000-0000-000000000000	\\x	-32768
2	32767	2147483647	9223372036854775807	4294967295	t	3.4028235e+38	1.7976931348623157e+308	99999999999999999999999999999999999999	9999999999999999999999999999999999999999999999999999999999999999999999999999	5874897-12-31	294276-12-31 23:59:59.999999	294276-12-31 23:59:59.999999+00	24:00:00	178956970 years 7 mons	ffffffff-ffff-ffff-ffff-ffffffffffff	\\xff	32767
3	\N	\N	\N	\N	\N	-Infinity	-Infinity	\N	\N	-infinity	-infinity	-infinity	\N	-2147483648 days	\N	\N	\N
4	\N	\N	\N	\N	\N	Infinity	Infinity	\N	\N	infinity	infinity	infinity	\N	2147483647 days	\N	\N	\N
5	\N	\N	\N	\N	\N	NaN	NaN	NaN	NaN	\N	\N	\N	\N	\N	\N	\N	\N
6	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	-2562047788:00:54.775807	\N	\N	\N
7	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	2562047788:00:54.775807	\N	\N	\N
8	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	2562047:47:16.854776	\N	\N	\N
9	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	2562047:47:16.854775	\N	\N	\N
10	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	-2562047:47:16.854776	\N	\N	\N
11	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	-2562047:47:16.854775	\N	\N	\N
12	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	294247-01-10 04:00:54.775807	294247-01-10 04:00:54.775807+00	\N	\N	\N	\N	\N
13	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	294247-01-10 04:00:54.775808	294247-01-10 04:00:54.775808+00	\N	\N	\N	\N	\N
14	\N	\N	\N	\N	\N	\N	\N	\N	\N	262142-12-31	262142-12-31 23:59:59.999999	262142-12-31 23:59:59.999999+00	\N	\N	\N	\N	\N
15	\N	\N	\N	\N	\N	\N	\N	\N	\N	262143-01-01	262143-01-01 00:00:00	262143-01-01 00:00:00+00	\N	\N	\N	\N	\N
16	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N
17	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	-infinity	\N	\N	\N
18	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	\N	infinity	\N	\N	\N
\.


--
-- Data for Name: t_extremes_nested; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_extremes_nested (id, v_date_array, v_daterange, v_dated, v_interval_array) FROM stdin;
1	{2024-01-01,infinity}	[2024-01-01,infinity)	(x,infinity)	{"1 day",2562047:47:16.854776}
2	{2024-01-01}	[2024-01-01,2024-02-01)	(infinity,2024-01-01)	{2562047:47:16.854775}
3	\N	\N	\N	\N
\.


--
-- Data for Name: t_float; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_float (id, v_real, v_double) FROM stdin;
1	NaN	NaN
2	Infinity	Infinity
3	-Infinity	-Infinity
4	-0	-0
5	1.1754944e-38	2.2250738585072014e-308
6	3.1415927	3.14159265358979
7	\N	\N
\.


--
-- Data for Name: t_int; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_int (id, v_smallint, v_integer, v_bigint) FROM stdin;
1	-32768	-2147483648	-9223372036854775808
2	32767	2147483647	9223372036854775807
3	0	0	0
4	\N	\N	\N
\.


--
-- Data for Name: t_int2vector; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_int2vector (id, v_vec) FROM stdin;
1	1 2 3
2	
3	-32768 32767
4	0
5	\N
\.


--
-- Data for Name: t_interval; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_interval (id, v_interval) FROM stdin;
1	1 year 2 mons 3 days 04:05:06
2	-1 days
3	00:00:00
4	01:30:00
5	\N
\.


--
-- Data for Name: t_json; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_json (id, v_json, v_jsonb) FROM stdin;
1	{"a":1,"b":[1,2,3]}	{"a": 1, "b": [1, 2, 3]}
2	null	null
3	\N	\N
\.


--
-- Data for Name: t_multirange; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_multirange (id, v_int4multirange, v_myrange_multi) FROM stdin;
1	{[1,10)}	{[1.5,10.5)}
2	{}	{}
3	\N	\N
\.


--
-- Data for Name: t_nested_array; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_nested_array (id, v_nested_array, v_arr_holder, v_pointdom, v_pointdom_array, v_boxed_point, v_myrange_array, v_rangedom) FROM stdin;
1	{"{1,2}","{3}"}	(L,"{""{1,2}""}")	(1,"a,b""c")	{"(1,\\"a,b\\"\\"c\\")","(2,plain)"}	(outer,"(3,""x y"")")	{"[1.5,10.5)",empty}	[2.5,3.5)
2	{"{}","{5,NULL}"}	("",)	(,"")	{NULL}	(,)	{NULL}	\N
3	\N	\N	\N	\N	\N	\N	\N
\.


--
-- Data for Name: t_net; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_net (id, v_inet, v_cidr, v_macaddr, v_macaddr8) FROM stdin;
1	192.168.1.1	192.168.1.0/24	08:00:2b:01:02:03	08:00:2b:01:02:03:04:05
2	::1	::/0	\N	\N
3	\N	\N	\N	\N
\.


--
-- Data for Name: t_numeric; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_numeric (id, v_typed, v_typed39, v_small, v_untyped) FROM stdin;
1	1234567890123456789012345678.1234567890	\N	\N	\N
2	\N	123456789.1234567890	\N	\N
3	\N	\N	NaN	NaN
4	0.0000000000	0.0000000000	0.00	0
5	-1.5000000000	-1.5000000000	-1.50	100.00
6	\N	\N	\N	12345.6789
7	\N	\N	\N	\N
\.


--
-- Data for Name: t_oid; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_oid (id, v_oid) FROM stdin;
1	0
2	2147483647
3	2147483648
4	4294967295
5	\N
\.


--
-- Data for Name: t_range; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_range (id, v_range) FROM stdin;
1	[1,10)
2	empty
3	(,5)
4	\N
\.


--
-- Data for Name: t_text; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_text (id, v_text, v_varchar, v_char) FROM stdin;
1			          
2	\N	\N	\N
3	hello	hello	hi        
\.


--
-- Data for Name: t_text_range; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_text_range (id, v_textrange) FROM stdin;
1	["a,b","c""d")
2	[" lead","trail ")
3	["",a)
4	(,z)
5	empty
6	\N
\.


--
-- Data for Name: t_time; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_time (id, v_time, v_timetz) FROM stdin;
1	24:00:00	24:00:00+00
2	00:00:00.000001	00:00:00.000001-05
3	\N	\N
\.


--
-- Data for Name: t_timestamp; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_timestamp (id, v_ts, v_tstz) FROM stdin;
1	infinity	infinity
2	-infinity	-infinity
3	2024-01-01 00:00:00	2023-12-31 18:30:00+00
4	2024-01-01 00:00:00.123456	2024-01-01 00:00:00.123456+00
5	0001-01-01 00:00:00	0001-01-01 00:00:00+00
6	0044-01-01 00:00:00 BC	0044-01-01 00:00:00+00 BC
7	294276-12-31 23:59:59.999999	294276-12-31 23:59:59.999999+00
8	\N	\N
\.


--
-- Data for Name: t_type_spelling; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_type_spelling (id, v_ts3, v_tstz0, v_time3, v_timetz2, v_ym, v_ds2, v_bpchar) FROM stdin;
1	2024-01-01 00:00:00.123	2024-01-01 00:00:01+00	12:34:56.789	12:34:56.79+02	1 year 2 mons	3 days 04:05:06.79	ab  
2	\N	\N	\N	\N	\N	\N	\N
\.


--
-- Data for Name: t_user_range; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_user_range (id, v_myrange) FROM stdin;
1	[1.5,10.5)
2	empty
3	\N
\.


--
-- Data for Name: t_uuid; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_uuid (id, v_uuid) FROM stdin;
1	00000000-0000-0000-0000-000000000000
2	a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11
3	\N
\.


--
-- Data for Name: t_v18_columns; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.t_v18_columns (id, v_named, v_no_inherit, v_after) FROM stdin;
1	alpha	beta	2024-01-01
2	gamma		\N
\.


--
-- Name: t_array t_array_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18146'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18146'::pg_catalog.oid);

ALTER TABLE ONLY public.t_array
    ADD CONSTRAINT t_array_pkey PRIMARY KEY (id);


--
-- Name: t_array_shape t_array_shape_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18154'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18154'::pg_catalog.oid);

ALTER TABLE ONLY public.t_array_shape
    ADD CONSTRAINT t_array_shape_pkey PRIMARY KEY (id);


--
-- Name: t_array_spelling t_array_spelling_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18162'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18162'::pg_catalog.oid);

ALTER TABLE ONLY public.t_array_spelling
    ADD CONSTRAINT t_array_spelling_pkey PRIMARY KEY (id);


--
-- Name: t_base_type t_base_type_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18208'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18208'::pg_catalog.oid);

ALTER TABLE ONLY public.t_base_type
    ADD CONSTRAINT t_base_type_pkey PRIMARY KEY (id);


--
-- Name: t_bit t_bit_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18076'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18076'::pg_catalog.oid);

ALTER TABLE ONLY public.t_bit
    ADD CONSTRAINT t_bit_pkey PRIMARY KEY (id);


--
-- Name: t_bytea t_bytea_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18084'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18084'::pg_catalog.oid);

ALTER TABLE ONLY public.t_bytea
    ADD CONSTRAINT t_bytea_pkey PRIMARY KEY (id);


--
-- Name: t_collate t_collate_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18116'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18116'::pg_catalog.oid);

ALTER TABLE ONLY public.t_collate
    ADD CONSTRAINT t_collate_pkey PRIMARY KEY (id);


--
-- Name: t_composite_matrix t_composite_matrix_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18187'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18187'::pg_catalog.oid);

ALTER TABLE ONLY public.t_composite_matrix
    ADD CONSTRAINT t_composite_matrix_pkey PRIMARY KEY (id);


--
-- Name: t_composite t_composite_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18179'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18179'::pg_catalog.oid);

ALTER TABLE ONLY public.t_composite
    ADD CONSTRAINT t_composite_pkey PRIMARY KEY (id);


--
-- Name: t_date t_date_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18042'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18042'::pg_catalog.oid);

ALTER TABLE ONLY public.t_date
    ADD CONSTRAINT t_date_pkey PRIMARY KEY (id);


--
-- Name: t_delimiter t_delimiter_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18218'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18218'::pg_catalog.oid);

ALTER TABLE ONLY public.t_delimiter
    ADD CONSTRAINT t_delimiter_pkey PRIMARY KEY (id);


--
-- Name: t_enum_domain t_enum_domain_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18138'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18138'::pg_catalog.oid);

ALTER TABLE ONLY public.t_enum_domain
    ADD CONSTRAINT t_enum_domain_pkey PRIMARY KEY (id);


--
-- Name: t_extremes_nested t_extremes_nested_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18301'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18301'::pg_catalog.oid);

ALTER TABLE ONLY public.t_extremes_nested
    ADD CONSTRAINT t_extremes_nested_pkey PRIMARY KEY (id);


--
-- Name: t_extremes t_extremes_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18290'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18290'::pg_catalog.oid);

ALTER TABLE ONLY public.t_extremes
    ADD CONSTRAINT t_extremes_pkey PRIMARY KEY (id);


--
-- Name: t_float t_float_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18036'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18036'::pg_catalog.oid);

ALTER TABLE ONLY public.t_float
    ADD CONSTRAINT t_float_pkey PRIMARY KEY (id);


--
-- Name: t_int2vector t_int2vector_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18022'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18022'::pg_catalog.oid);

ALTER TABLE ONLY public.t_int2vector
    ADD CONSTRAINT t_int2vector_pkey PRIMARY KEY (id);


--
-- Name: t_int t_int_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18010'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18010'::pg_catalog.oid);

ALTER TABLE ONLY public.t_int
    ADD CONSTRAINT t_int_pkey PRIMARY KEY (id);


--
-- Name: t_interval t_interval_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18060'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18060'::pg_catalog.oid);

ALTER TABLE ONLY public.t_interval
    ADD CONSTRAINT t_interval_pkey PRIMARY KEY (id);


--
-- Name: t_json t_json_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18124'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18124'::pg_catalog.oid);

ALTER TABLE ONLY public.t_json
    ADD CONSTRAINT t_json_pkey PRIMARY KEY (id);


--
-- Name: t_multirange t_multirange_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18262'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18262'::pg_catalog.oid);

ALTER TABLE ONLY public.t_multirange
    ADD CONSTRAINT t_multirange_pkey PRIMARY KEY (id);


--
-- Name: t_nested_array t_nested_array_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18282'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18282'::pg_catalog.oid);

ALTER TABLE ONLY public.t_nested_array
    ADD CONSTRAINT t_nested_array_pkey PRIMARY KEY (id);


--
-- Name: t_net t_net_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18132'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18132'::pg_catalog.oid);

ALTER TABLE ONLY public.t_net
    ADD CONSTRAINT t_net_pkey PRIMARY KEY (id);


--
-- Name: t_numeric t_numeric_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18030'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18030'::pg_catalog.oid);

ALTER TABLE ONLY public.t_numeric
    ADD CONSTRAINT t_numeric_pkey PRIMARY KEY (id);


--
-- Name: t_oid t_oid_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18016'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18016'::pg_catalog.oid);

ALTER TABLE ONLY public.t_oid
    ADD CONSTRAINT t_oid_pkey PRIMARY KEY (id);


--
-- Name: t_range t_range_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18195'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18195'::pg_catalog.oid);

ALTER TABLE ONLY public.t_range
    ADD CONSTRAINT t_range_pkey PRIMARY KEY (id);


--
-- Name: t_text t_text_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18098'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18098'::pg_catalog.oid);

ALTER TABLE ONLY public.t_text
    ADD CONSTRAINT t_text_pkey PRIMARY KEY (id);


--
-- Name: t_text_range t_text_range_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18254'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18254'::pg_catalog.oid);

ALTER TABLE ONLY public.t_text_range
    ADD CONSTRAINT t_text_range_pkey PRIMARY KEY (id);


--
-- Name: t_time t_time_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18054'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18054'::pg_catalog.oid);

ALTER TABLE ONLY public.t_time
    ADD CONSTRAINT t_time_pkey PRIMARY KEY (id);


--
-- Name: t_timestamp t_timestamp_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18048'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18048'::pg_catalog.oid);

ALTER TABLE ONLY public.t_timestamp
    ADD CONSTRAINT t_timestamp_pkey PRIMARY KEY (id);


--
-- Name: t_type_spelling t_type_spelling_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18068'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18068'::pg_catalog.oid);

ALTER TABLE ONLY public.t_type_spelling
    ADD CONSTRAINT t_type_spelling_pkey PRIMARY KEY (id);


--
-- Name: t_user_range t_user_range_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18236'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18236'::pg_catalog.oid);

ALTER TABLE ONLY public.t_user_range
    ADD CONSTRAINT t_user_range_pkey PRIMARY KEY (id);


--
-- Name: t_uuid t_uuid_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18090'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18090'::pg_catalog.oid);

ALTER TABLE ONLY public.t_uuid
    ADD CONSTRAINT t_uuid_pkey PRIMARY KEY (id);


--
-- Name: t_v18_columns t_v18_columns_pkey; Type: CONSTRAINT; Schema: public; Owner: postgres
--


-- For binary upgrade, must preserve pg_class oids and relfilenodes
SELECT pg_catalog.binary_upgrade_set_next_index_pg_class_oid('18313'::pg_catalog.oid);
SELECT pg_catalog.binary_upgrade_set_next_index_relfilenode('18313'::pg_catalog.oid);

ALTER TABLE ONLY public.t_v18_columns
    ADD CONSTRAINT t_v18_columns_pkey PRIMARY KEY (id);


--
-- PostgreSQL database dump complete
--

\unrestrict Vr4arE06bu7IZmPJcpa0fdhR6zifDPgzPd7E6hJwzKVZ0hSd1RILWdBSNLUyLq6

