package eu.silvain.deployer.keycloak;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import eu.silvain.deployer.keycloak.AccessClaimBuilder.GroupData;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

class AccessClaimBuilderTest {

    private static GroupData g(String id, Map<String, List<String>> attrs, String... roles) {
        return new GroupData(id, "Groupe " + id, attrs, List.of(roles));
    }

    @SuppressWarnings("unchecked")
    private static List<Map<String, Object>> groupes(Map<String, Object> claim) {
        return (List<Map<String, Object>>) claim.get("groupes");
    }

    @Test
    void chaqueGroupeGardeSonPerimetreEtSesRolesSansProduitCroise() {
        var claim = AccessClaimBuilder.build(List.of(
            g("b", Map.of("perimetre", List.of("rcl")), "applications.read"),
            g("a", Map.of("perimetre", List.of("losc")), "applications.operate", "applications.read")));
        assertEquals(1, claim.get("version"));
        var gs = groupes(claim);
        assertEquals(2, gs.size());
        assertEquals("a", gs.get(0).get("id"), "ordre déterministe par identifiant");
        assertEquals("losc", gs.get(0).get("perimetre"));
        assertEquals(List.of("applications.operate", "applications.read"), gs.get(0).get("roles"));
        assertEquals("rcl", gs.get(1).get("perimetre"));
        assertEquals(List.of("applications.read"), gs.get(1).get("roles"));
    }

    @Test
    void perimetreAbsentMultipleOuInvalideEcarteLeGroupe() {
        for (var attrs : List.<Map<String, List<String>>>of(
            Map.of("perimetre", List.of()),
            Map.of("perimetre", List.of("a", "b")),
            Map.of("perimetre", List.of("")),
            Map.of("perimetre", List.of("a b")),
            Map.of("perimetre", List.of("*")),
            Map.of("perimetre", List.of("TOUS")),
            Map.of("perimetre", List.of("a/b")))) {
            assertTrue(groupes(AccessClaimBuilder.build(List.of(g("x", attrs, "applications.read")))).isEmpty(), attrs.toString());
        }
    }

    @Test
    void tousEstAccepteSeulementSousSaFormeExacte() {
        var gs = groupes(AccessClaimBuilder.build(List.of(g("x", Map.of("perimetre", List.of("tous")), "applications.read"))));
        assertEquals("tous", gs.get(0).get("perimetre"));
    }

    @Test
    void groupeSansAttributDeDroitsEstIgnoreEtGroupeGlobalPorteUnPerimetreNul() {
        var gs = groupes(AccessClaimBuilder.build(List.of(
            g("autre", Map.of(), "applications.read"),
            g("glob", Map.of("deployer_global", List.of("true")), "coolify-links.read"))));
        assertEquals(1, gs.size());
        assertEquals("glob", gs.get(0).get("id"));
        assertTrue(gs.get(0).containsKey("perimetre"));
        assertNull(gs.get(0).get("perimetre"));
    }

    @Test
    void groupeAGlobalEtPerimetreEstEcarte() {
        var attrs = Map.of("deployer_global", List.of("true"), "perimetre", List.of("losc"));
        assertTrue(groupes(AccessClaimBuilder.build(List.of(g("x", attrs, "applications.read")))).isEmpty());
    }

    @Test
    void tropDeGroupesNeDonneAucunDroitPlutotQueDesDroitsTronques() {
        var many = new ArrayList<GroupData>();
        for (int i = 0; i < 65; i++) {
            many.add(g(String.format("g%03d", i), Map.of("perimetre", List.of("losc")), "applications.read"));
        }
        assertTrue(groupes(AccessClaimBuilder.build(many)).isEmpty());
    }

    @Test
    void rolesDoublonsSontRetiresEtLeClaimVideResteValide() {
        var gs = groupes(AccessClaimBuilder.build(List.of(g("x", Map.of("perimetre", List.of("losc")), "a.read", "a.read"))));
        assertEquals(List.of("a.read"), gs.get(0).get("roles"));
        assertEquals(List.of(), groupes(AccessClaimBuilder.build(List.of())));
    }

    @Test
    void groupeUniverselExpliciteCouvreTousLesPerimetresEtPeutMelangerLesDroits() {
        var gs = groupes(AccessClaimBuilder.build(List.of(
            g("u", Map.of("deployer_universel", List.of("true"), "deployer_default", List.of("administrator")),
                "applications.operate", "access.manage"))));
        assertEquals(1, gs.size());
        assertEquals("tous", gs.get(0).get("perimetre"));
        assertEquals(Boolean.TRUE, gs.get(0).get("universel"));
        assertEquals(List.of("access.manage", "applications.operate"), gs.get(0).get("roles"));
    }

    @Test
    void marquageUniverselInvalideOuMelleAUnPerimetreNeDonneAucunDroit() {
        for (var attrs : List.<Map<String, List<String>>>of(
            Map.of("deployer_universel", List.of("TRUE")),
            Map.of("deployer_universel", List.of("true", "true")),
            Map.of("deployer_universel", List.of()),
            Map.of("deployer_universel", List.of("true"), "perimetre", List.of("losc")),
            Map.of("deployer_universel", List.of("true"), "deployer_global", List.of("true")))) {
            assertTrue(groupes(AccessClaimBuilder.build(List.of(g("x", attrs, "applications.read")))).isEmpty(), attrs.toString());
        }
        // sans marquage, l'absence d'attribut n'accorde rien (même avec un nom « Deployer | Administrator »)
        assertTrue(groupes(AccessClaimBuilder.build(List.of(g("x", Map.of("deployer_default", List.of("administrator")), "access.manage")))).isEmpty());
    }
}
