# The build root `scripts/rpm.py` makes `pgdt`'s RPM in: a Fedora holding what
# `pgdt.spec` says it needs to build, installed by reading the spec, so the
# spec alone states it. Built by that script, never by hand: it stages the
# spec beside this file and names the Fedora.
#
# **Not pinned by digest, unlike the release image** (`release/Dockerfile`):
# an RPM is its Fedora's build, by the compilers and the glibc that Fedora
# carries on the day, and a build service's builder reads the live repositories
# too. `rpm.py image` rebuilds it from today's.
ARG FEDORA
FROM registry.fedoraproject.org/fedora:${FEDORA}

# `rpm-build` builds, `rpmdevtools` fetches the spec's source URL (`spectool`),
# `rpmlint` is there to be run by hand, and `cargo` vendors the crates. The builddep
# plugin is dnf's own.
COPY pgdt.spec /opt/pgdt.spec
RUN dnf -y install --setopt=install_weak_deps=False \
        'dnf5-command(builddep)' cargo rpm-build rpmdevtools rpmlint xz \
    && dnf -y builddep --setopt=install_weak_deps=False /opt/pgdt.spec \
    && dnf clean all
