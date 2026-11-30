# Canonical upstream pin for this adapter. Sourced by its build scripts.
pin=9f61540f41ce53fc9e4ffbd00c5ff1b069e2f9fc
digest=d3ed6a12980befce82e2c38aec3b1ff25fb59a3f6aa90b694b44adf9b03e409c
lock_sha=8bd4fd1b4053df7df145bf872bf30cdee408d14e43356eabcae2c707060cd303

check_staged_pin() {
    if [[ ! -f upstream/.splitcast-pin ]] ||
       [[ "$(cat upstream/.splitcast-pin)" != "$pin" ]]; then
        echo "Staged source is absent or not pinned to $pin; preserve it separately and run prepare-upstream.sh." >&2
        return 1
    fi
    printf '%s  %s\n' "$lock_sha" upstream/Cargo.lock.pinned | sha256sum -c -
}
