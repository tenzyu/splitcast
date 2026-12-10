------------------------- MODULE Generations -------------------------
EXTENDS Naturals, FiniteSets, TLC
CONSTANT Mode
ASSUME Mode \in {"Exclusive", "Retained", "Parallel"}

\* Fixed distinct physical identities. Two possible producer generations,
\* their two reader generations, and one independent resource.
G == 1..5
Producer == {1,2}
Reader == {3,4}
Key(g) == IF g \in Producer THEN 1 ELSE IF g \in Reader THEN 2 ELSE 3
Deps(g) == CASE g = 3 -> {1} [] g = 4 -> {2} [] OTHER -> {}
Phases == {"new","preparing","prepared","published","revoked",
           "retiring","uncertain","unknownMount","released"}
Tickets == {"none","ready","retire"}
VARIABLES phase, ticket, target, faults, holds, certified
vars == <<phase,ticket,target,faults,holds,certified>>

Live(s,g) == s[g] \notin {"new","released"}
Published(s,g) == s[g] = "published"
Active(s,g) == s[g] \in {"preparing","prepared","published"}
Usable(s,h,g) ==
    /\ Published(s,g)
    /\ \A x \in G : g \notin h[x]
    /\ \A d \in Deps(g) : Published(s,d) /\ \A x \in G : d \notin h[x]
Protected(s,h,g) ==
    \E x \in G : Live(s,x) /\ g \in (Deps(x) \cup h[x])

\* A producer's revoked publication cannot authorize its readers.
Close(s) == [g \in G |-> IF Active(s,g) /\ \E d \in Deps(g): ~Published(s,d)
                          THEN "revoked" ELSE s[g]]
Revoke(s,g) == IF Active(s,g) THEN [s EXCEPT ![g] = "revoked"] ELSE s

Init ==
    /\ phase = [g \in G |-> "new"]
    /\ ticket = [g \in G |-> "none"]
    /\ target = 1
    /\ faults = {}
    /\ holds = [g \in G |-> {}]
    /\ certified = {}

Wanted(g) ==
    CASE g \in Producer -> target = g
      [] g = 3 -> target # 0 /\ Published(phase,1)
      [] g = 4 -> target # 0 /\ Published(phase,2)
      [] OTHER -> target # 0
CanAcquire(g) ==
    /\ phase[g] = "new"
    /\ Wanted(g)
    /\ \A d \in Deps(g): Usable(phase,holds,d)
    /\ IF g \in Reader THEN \A x \in Reader \ {g}: ~Live(phase,x)
       ELSE IF g \in Producer /\ Mode = "Exclusive"
            THEN \A x \in Producer \ {g}: ~Live(phase,x)
            ELSE TRUE
    /\ \A x \in faults: Key(x) # Key(g) \/
          (g=2 /\ x=1 /\ Mode="Parallel")
Acquire(g) ==
    /\ CanAcquire(g)
    /\ phase' = [phase EXCEPT ![g] = "preparing"]
    /\ ticket' = [ticket EXCEPT ![g] = "ready"]
    /\ UNCHANGED <<target,faults,holds,certified>>
\* Native acquisition may have taken effect without returning an owner.
UnknownAcquire(g) ==
    /\ CanAcquire(g)
    /\ LET s == [phase EXCEPT ![g] = "unknownMount"]
           h == IF g=2 /\ Mode="Retained" /\ Live(phase,1)
                THEN {1} ELSE {}
       IN /\ phase' = Close(IF h={} THEN s ELSE Revoke(s,1))
          /\ holds' = [holds EXCEPT ![g] = h \cup Deps(g)]
    /\ faults' = faults \cup {g}
    /\ UNCHANGED <<ticket,target,certified>>

Ready(g) ==
    /\ ticket[g] = "ready"
    /\ phase[g] \in {"preparing","revoked"}
    /\ phase' = [phase EXCEPT ![g] = IF @="preparing" THEN "prepared" ELSE "revoked"]
    /\ ticket' = [ticket EXCEPT ![g] = "none"]
    /\ UNCHANGED <<target,faults,holds,certified>>
ReadyFail(g) ==
    /\ ticket[g] = "ready"
    /\ LET s == [phase EXCEPT ![g] = "uncertain"]
           h == IF g=2 /\ Mode="Retained" /\ Live(phase,1)
                THEN {1} ELSE {}
       IN /\ phase' = Close(IF h={} THEN s ELSE Revoke(s,1))
          /\ holds' = [holds EXCEPT ![g] = h]
    /\ ticket' = [ticket EXCEPT ![g] = "none"]
    /\ faults' = faults \cup {g}
    /\ UNCHANGED <<target,certified>>

Publish(g) ==
    /\ phase[g] = "prepared"
    /\ Wanted(g)
    /\ g \notin faults
    /\ \A d \in Deps(g): Usable(phase,holds,d)
    /\ IF g \in Producer /\ Mode # "Parallel"
       THEN \A x \in Producer \ {g}: ~Live(phase,x)
       ELSE TRUE
    /\ LET s == [phase EXCEPT ![g]="published"]
       IN phase' = Close(IF g=2 THEN Revoke(s,1) ELSE s)
    /\ UNCHANGED <<ticket,target,faults,holds,certified>>
Replace ==
    /\ target=1
    /\ Published(phase,1)
    /\ target'=2
    /\ phase'=IF Mode="Exclusive" THEN Close(Revoke(phase,1)) ELSE phase
    /\ UNCHANGED <<ticket,faults,holds,certified>>
Shutdown ==
    /\ target # 0
    /\ target'=0
    /\ phase'=[g \in G |-> IF Active(phase,g) THEN "revoked" ELSE phase[g]]
    /\ UNCHANGED <<ticket,faults,holds,certified>>
RevokeRetained ==
    /\ Mode="Retained"
    /\ target=2 /\ phase[2]="prepared" /\ Active(phase,1)
    /\ phase'=Close(Revoke(phase,1))
    /\ UNCHANGED <<ticket,target,faults,holds,certified>>
ObserveFail(g) ==
    /\ Published(phase,g)
    /\ phase'=Close([phase EXCEPT ![g]="uncertain"])
    /\ faults'=faults \cup {g}
    /\ UNCHANGED <<ticket,target,holds,certified>>
StartRetire(g) ==
    /\ phase[g]="revoked" \/ (phase[g]="uncertain" /\ target=0)
    /\ ticket[g]="none"
    /\ ~Protected(phase,holds,g)
    /\ phase'=[phase EXCEPT ![g]="retiring"]
    /\ ticket'=[ticket EXCEPT ![g]="retire"]
    /\ UNCHANGED <<target,faults,holds,certified>>
Retire(g) ==
    /\ ticket[g]="retire"
    /\ phase[g]="retiring"
    /\ ~Protected(phase,holds,g)
    /\ phase'=[phase EXCEPT ![g]="released"]
    /\ ticket'=[ticket EXCEPT ![g]="none"]
    /\ certified'=certified \cup {g}
    /\ faults'=faults \ {g}
    /\ holds'=[holds EXCEPT ![g]={}]
    /\ UNCHANGED target
RetireFail(g) ==
    /\ ticket[g]="retire"
    /\ phase[g]="retiring"
    /\ LET s == [phase EXCEPT ![g]="uncertain"]
       IN phase'=IF g=1 /\ Mode="Retained" THEN Close(Revoke(s,2)) ELSE s
    /\ ticket'=[ticket EXCEPT ![g]="none"]
    /\ faults'=faults \cup {g}
    /\ UNCHANGED <<target,holds,certified>>

\* Mismatched / duplicated tickets are stutters. Ready and retire for one
\* identity are distinct operation ids; retry serials are abstracted away.
Replay(g,k) ==
    /\ ticket[g] # k
    /\ UNCHANGED vars
Advance(g) == Acquire(g) \/ Ready(g) \/ Publish(g) \/ StartRetire(g) \/ Retire(g)
Next == Replace \/ Shutdown \/ RevokeRetained \/
    \E g \in G: Advance(g) \/ UnknownAcquire(g) \/ ReadyFail(g) \/
                 ObserveFail(g) \/ RetireFail(g) \/
                 (\E k \in {"ready","retire"}: Replay(g,k))
Spec == Init /\ [][Next]_vars
         /\ \A g \in G: WF_vars(Advance(g))
         /\ WF_vars(RevokeRetained)

TypeOK ==
    /\ phase \in [G -> Phases] /\ ticket \in [G -> Tickets]
    /\ target \in 0..2 /\ faults \subseteq G
    /\ holds \in [G -> SUBSET G] /\ certified \subseteq G
UniquePublication ==
    \A g,h \in G: (Published(phase,g) /\ Published(phase,h) /\ Key(g)=Key(h)) => g=h
NoDangling ==
    \A g \in G: Live(phase,g) => \A d \in Deps(g) \cup holds[g]: Live(phase,d)
PublishedDependencies ==
    \A g \in G: Published(phase,g) => \A d \in Deps(g): Published(phase,d)
ExclusiveOwnership ==
    /\ (Mode="Exclusive" => ~(Live(phase,1) /\ Live(phase,2)))
    /\ ~(Live(phase,3) /\ Live(phase,4))
ReleaseEvidence ==
    /\ certified = {g \in G: phase[g]="released"}
    /\ \A g \in G: (ticket[g]="ready" => phase[g] \in {"preparing","revoked"})
    /\ \A g \in G: (ticket[g]="retire" <=> phase[g]="retiring")
NoFaultPublication == \A g \in faults: ~Published(phase,g)
NoPublishAfterShutdown == target=0 => \A g \in G: ~Published(phase,g)
Done == \A g \in G: ~Live(phase,g)
ConditionalDrain == (([] (faults={})) /\ <> (target=0)) => <> Done
ConditionalPublish == (([] (faults={})) /\ <>[] (target=2)) => <>[] Published(phase,2)
=============================================================================
